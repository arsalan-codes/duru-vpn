// Built inside the pinned Radiance module with novpn. Duru owns the VPN.
package main

import (
	"context"
	"net/netip"
	"os"
	"os/signal"
	"path/filepath"
	"syscall"

	"github.com/getlantern/radiance/backend"
	"github.com/getlantern/radiance/common/deviceid"
)

func main() {
	addr, err := netip.ParseAddrPort(os.Getenv("RADIANCE_SOCKS_ADDRESS"))
	if len(os.Args) != 2 || err != nil || !addr.Addr().IsLoopback() || addr.Port() == 0 {
		os.Exit(2)
	}
	syscall.Umask(0077)
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	dir := os.Args[1]
	client, err := backend.NewLocalBackend(ctx, backend.Options{
		DeviceID:         deviceid.Get(dir),
		DataDir:          dir,
		LogDir:           filepath.Join(dir, "logs"),
		Locale:           "en",
		LogLevel:         "error",
		TelemetryConsent: false,
	})
	if err != nil {
		os.Exit(3)
	}
	client.Start()
	if err = client.ConnectVPN(ctx, ""); err != nil {
		client.Close()
		os.Exit(4)
	}
	<-ctx.Done()
	client.Close()
}
