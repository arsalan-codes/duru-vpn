// Duru VPN's standalone adapter for Psiphon Tunnel Core.
package main

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"

	"github.com/Psiphon-Labs/psiphon-tunnel-core/psiphon"
	"golang.org/x/sys/unix"
)

const maxProfileBytes = 2 << 20

type profile struct {
	Config     json.RawMessage `json:"config"`
	ServerList string          `json:"server_list"`
}

type markedSockets int

func (m markedSockets) BindToDevice(fd int) (string, error) {
	return "", unix.SetsockoptInt(fd, unix.SOL_SOCKET, unix.SO_MARK, int(m))
}

type resolver []string

func (r resolver) GetDNSServers() []string { return r }

func dnsServers() resolver {
	readResolvers := func(path string) []string {
		data, _ := os.ReadFile(path)
		var hosts []string
		for _, line := range strings.Split(string(data), "\n") {
			fields := strings.Fields(line)
			if len(fields) >= 2 && fields[0] == "nameserver" {
				hosts = append(hosts, fields[1])
			}
		}
		return hosts
	}
	hosts := strings.Fields(os.Getenv("DURU_VPN_PSIPHON_DNS"))
	if len(hosts) == 0 {
		hosts = append(readResolvers("/run/systemd/resolve/resolv.conf"), readResolvers("/etc/resolv.conf")...)
	}
	var out resolver
	for _, host := range hosts {
		if ip := net.ParseIP(host); ip != nil && !ip.IsLoopback() && !ip.IsUnspecified() {
			out = append(out, host)
		}
	}
	return out
}

func run() error {
	port := flag.Int("port", 0, "Duru VPN SOCKS port")
	data := flag.String("data", "", "private state directory")
	mark := flag.Int("mark", 0, "Linux socket routing mark")
	upstream := flag.Int("upstream-port", 0, "local SOCKS5 carrier port")
	flag.Parse()
	if *upstream < 0 || *upstream > 65535 {
		return errors.New("invalid upstream port")
	}
	if *port <= 0 || *port > 65535 || *data == "" {
		return errors.New("invalid SOCKS port or data directory")
	}

	raw, err := io.ReadAll(io.LimitReader(os.Stdin, maxProfileBytes+1))
	if err != nil || len(raw) > maxProfileBytes {
		return errors.New("could not read Psiphon profile")
	}
	var input profile
	if err := json.Unmarshal(raw, &input); err != nil {
		return errors.New("invalid Psiphon profile JSON")
	}

	// Emit only operational state. Provider URLs, server entries and other
	// details in upstream notices must stay out of Duru VPN's logs.
	receiver := psiphon.NewNoticeReceiver(func(raw []byte) {
		var notice struct {
			Type string `json:"noticeType"`
			Data struct {
				Count int `json:"count"`
			} `json:"data"`
		}
		if json.Unmarshal(raw, &notice) == nil && notice.Type == "Tunnels" {
			fmt.Printf("tunnels %d\n", notice.Data.Count)
		}
	})
	if err := psiphon.SetNoticeWriter(receiver); err != nil {
		return errors.New("could not initialize Psiphon notices")
	}
	defer psiphon.ResetNoticeWriter()

	// These upstream-only options are absent from the Cluvex config type.
	// Drop them before decoding so both versions use the safe false default.
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(input.Config, &fields); err != nil || fields == nil {
		return errors.New("invalid Psiphon provider configuration")
	}
	for key := range fields {
		switch strings.ToLower(key) {
		case "useunixdomainsockets", "enablelocalhttpproxydirect", "disabledatastorefilelock":
			delete(fields, key)
		}
	}
	rawConfig, err := json.Marshal(fields)
	if err != nil {
		return errors.New("invalid Psiphon provider configuration")
	}
	config, err := psiphon.LoadConfig(rawConfig)
	if err != nil {
		return errors.New("Psiphon rejected the provider configuration")
	}
	// Separate server databases across profiles and keep the only listener
	// on Duru VPN's configured loopback address.
	digest := sha256.Sum256(raw)
	config.DataRootDirectory = filepath.Join(*data, fmt.Sprintf("%x", digest))
	if err := os.MkdirAll(config.DataRootDirectory, 0700); err != nil {
		return errors.New("could not initialize the private Psiphon data directory")
	}
	// Keep the ephemeral carrier port out of the persistent profile digest.
	if *upstream > 0 {
		config.UpstreamProxyURL = fmt.Sprintf("socks5://127.0.0.1:%d", *upstream)
	}
	config.ListenInterface = ""
	config.LocalSocksProxyPort = *port
	config.DisableTunnels = false
	config.DisableLocalSocksProxy = false
	config.DisableLocalHTTPProxy = true
	config.SplitTunnelOwnRegion = false
	config.SplitTunnelRegions = nil
	config.InproxyEnableProxy = false
	config.EmitDiagnosticNotices = false
	config.UseNoticeFiles = nil
	if *mark != 0 {
		servers := dnsServers()
		if len(servers) == 0 {
			return errors.New("Psiphon TUN needs upstream DNS servers in resolv.conf or DURU_VPN_PSIPHON_DNS")
		}
		config.DeviceBinder = markedSockets(*mark)
		config.DNSServerGetter = servers
		config.AllowDefaultDNSResolverWithBindToDevice = false
	}

	if err := config.Commit(true); err != nil {
		return errors.New("Psiphon provider configuration is incomplete or invalid")
	}
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	if err := psiphon.OpenDataStore(config); err != nil {
		return errors.New("could not open the Psiphon server database")
	}
	defer psiphon.CloseDataStore()
	if strings.TrimSpace(input.ServerList) != "" {
		if err := psiphon.ImportEmbeddedServerEntries(ctx, config, "", input.ServerList); err != nil && ctx.Err() == nil {
			return errors.New("could not import the provider's embedded server list")
		}
	}
	controller, err := psiphon.NewController(config)
	if err != nil {
		return errors.New("could not initialize the Psiphon controller")
	}
	controller.Run(ctx)
	if ctx.Err() == nil {
		return errors.New("Psiphon controller exited unexpectedly")
	}
	return nil
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
