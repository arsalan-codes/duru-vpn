// Built inside the pinned Radiance module with novpn. Duru owns the VPN.
package main

import (
	"context"
	"fmt"
	"net/netip"
	"os"
	"os/signal"
	"path/filepath"
	"syscall"

	"github.com/getlantern/radiance/backend"
	"github.com/getlantern/radiance/common/deviceid"
)

// fatal reports the real cause on stderr before exiting. Duru captures and
// surfaces these lines, so a startup failure is never just an exit code.
// Exit codes stay stable: 2 = arguments/env, 3 = backend, 4 = connect.
func fatal(code int, stage string, err error) {
	fmt.Fprintf(os.Stderr, "lantern: %s failed: %v\n", stage, err)
	os.Exit(code)
}

func main() {
	addr, err := netip.ParseAddrPort(os.Getenv("RADIANCE_SOCKS_ADDRESS"))
	if len(os.Args) != 2 || err != nil || !addr.Addr().IsLoopback() || addr.Port() == 0 {
		fmt.Fprintln(os.Stderr, "lantern: expected a data directory argument and a loopback RADIANCE_SOCKS_ADDRESS")
		os.Exit(2)
	}
	restrictUmask()
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	dir := os.Args[1]
	client, err := backend.NewLocalBackend(ctx, backend.Options{
		DeviceID:         deviceid.Get(dir),
		DataDir:          dir,
		LogDir:           filepath.Join(dir, "logs"),
		Locale:           "en",
		LogLevel:         "warn",
		TelemetryConsent: false,
	})
	if err != nil {
		fatal(3, "backend startup", err)
	}
	client.Start()
	// First run creates an anonymous user and fetches the Smart Location
	// config through kindling transports before the SOCKS inbound opens.
	// On a filtered network that can take several minutes of retries;
	// Duru allows for it and can cancel through ctx at any time.
	fmt.Fprintln(os.Stderr, "lantern: connecting (first run may take several minutes while Lantern fetches its configuration)")
	if err = client.ConnectVPN(ctx, ""); err != nil {
		client.Close()
		if ctx.Err() != nil {
			// Cancelled by Duru (Disconnect/shutdown), not a failure.
			os.Exit(0)
		}
		fatal(4, "connect", err)
	}
	fmt.Fprintln(os.Stderr, "lantern: connected")
	<-ctx.Done()
	client.Close()
}
