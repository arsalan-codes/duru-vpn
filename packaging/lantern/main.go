// Built inside the pinned Radiance module with novpn. Duru owns the VPN.
package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net/netip"
	"os"
	"os/signal"
	"path/filepath"
	"syscall"
	"time"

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

// chosenCountry is the user's Lantern location choice from Duru:
// empty means Smart Location. An invalid value is ignored loudly
// rather than failing the connection.
func chosenCountry() string {
	raw := os.Getenv("DURU_LANTERN_COUNTRY")
	country, ok := normalizeCountry(raw)
	if !ok {
		fmt.Fprintf(os.Stderr, "lantern: ignoring invalid DURU_LANTERN_COUNTRY %q, using Smart Location\n", raw)
		return ""
	}
	return country
}

func serverInfos(client *backend.LocalBackend) []serverInfo {
	servers := client.AllServers()
	infos := make([]serverInfo, 0, len(servers))
	for _, s := range servers {
		infos = append(infos, serverInfo{
			Tag:         s.Tag,
			CountryCode: s.Location.CountryCode,
			Country:     s.Location.Country,
			City:        s.Location.City,
		})
	}
	return infos
}

// writeLocations caches the countries Lantern currently offers in
// <dir>/locations.json for Duru's picker. Country and city only: no
// server tags or addresses leave the sidecar.
func writeLocations(dir string, infos []serverInfo) {
	entries := locationEntries(infos)
	if len(entries) == 0 {
		return
	}
	data, err := json.Marshal(entries)
	if err != nil {
		return
	}
	tmp := filepath.Join(dir, "locations.json.tmp")
	if err := os.WriteFile(tmp, data, 0o600); err != nil {
		return
	}
	_ = os.Rename(tmp, filepath.Join(dir, "locations.json"))
}

// applyCountry moves a live tunnel onto a server in the chosen
// country. It reports whether the choice is in effect; when Lantern
// does not offer the country the tunnel stays on Smart Location and
// the log says so plainly, so the fallback is never silent.
func applyCountry(client *backend.LocalBackend, dir, country string) bool {
	infos := serverInfos(client)
	writeLocations(dir, infos)
	tag := pickTag(infos, country)
	if tag == "" {
		fmt.Fprintf(os.Stderr, "lantern: location %s is not offered for this account right now, using Smart Location\n", country)
		return false
	}
	if err := client.SelectServer(tag); err != nil {
		fmt.Fprintf(os.Stderr, "lantern: could not switch to location %s (%v), using Smart Location\n", country, err)
		return false
	}
	fmt.Fprintf(os.Stderr, "lantern: location set to %s\n", country)
	return true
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
	country := chosenCountry()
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
	// Servers cached from an earlier run already name their country:
	// connect straight to the chosen one when it is there. On a first
	// run the list only exists after the config fetch inside
	// ConnectVPN, so connect Smart first and switch live below.
	infos := serverInfos(client)
	writeLocations(dir, infos)
	tag := pickTag(infos, country)
	// First run creates an anonymous user and fetches the Smart Location
	// config through kindling transports before the SOCKS inbound opens.
	// On a filtered network that can take several minutes of retries;
	// Duru allows for it and can cancel through ctx at any time.
	fmt.Fprintln(os.Stderr, "lantern: connecting (first run may take several minutes while Lantern fetches its configuration)")
	if err = client.ConnectVPN(ctx, tag); err != nil {
		if tag != "" && ctx.Err() == nil {
			// The cached server vanished or refused: Smart Location
			// is the honest fallback, not a failed connection.
			fmt.Fprintf(os.Stderr, "lantern: location %s connect failed (%v), retrying with Smart Location\n", country, err)
			err = client.ConnectVPN(ctx, "")
		}
		if err != nil {
			client.Close()
			if ctx.Err() != nil {
				// Cancelled by Duru (Disconnect/shutdown), not a failure.
				os.Exit(0)
			}
			fatal(4, "connect", err)
		}
	}
	fmt.Fprintln(os.Stderr, "lantern: connected")
	if country != "" && tag == "" {
		applyCountry(client, dir, country)
	} else {
		writeLocations(dir, serverInfos(client))
		if country != "" {
			fmt.Fprintf(os.Stderr, "lantern: location set to %s\n", country)
		}
	}
	// Keep the picker cache current while connected; Lantern can
	// change the offered countries under a live tunnel.
	go func() {
		ticker := time.NewTicker(5 * time.Minute)
		defer ticker.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-ticker.C:
				writeLocations(dir, serverInfos(client))
			}
		}
	}()
	<-ctx.Done()
	client.Close()
}
