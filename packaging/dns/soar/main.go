// Duru VPN Soar client: local SOCKS5 listener backed by getlantern/soar.
//
// Soar's Go client already names the destination per stream; this small
// sidecar only speaks SOCKS5 on a loopback port so Duru VPN can supervise
// it like every other engine. No HTTP CONNECT, no UDP, no authentication:
// the public SOCKS port with Pause/auth handling belongs to Duru VPN.
package main

import (
	"context"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"os/signal"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/getlantern/soar"
)

const usage = "usage: soar-client -zone ZONE -pubkey BASE64 -listen 127.0.0.1:PORT " +
	"[-resolver ADDR ...] [-discover] [-country CC] [-tcp auto|on|only|off]"

type options struct {
	zone      string
	pubkey    string
	listen    string
	resolvers []string
	discover  bool
	country   string
	tcp       string
}

func normalizeResolver(raw string) (string, error) {
	s := strings.TrimSpace(raw)
	if ap, err := netip.ParseAddrPort(s); err == nil && ap.Port() != 0 {
		return ap.String(), nil
	}
	if a, err := netip.ParseAddr(s); err == nil {
		return netip.AddrPortFrom(a, 53).String(), nil
	}
	return "", fmt.Errorf("resolver %q must be an IP or IP:port address", raw)
}

func validateListen(raw string) error {
	host, port, err := net.SplitHostPort(raw)
	if err != nil {
		return errors.New("listen must be a loopback IP:port such as 127.0.0.1:10866")
	}
	ip, err := netip.ParseAddr(host)
	if err != nil || !ip.IsLoopback() {
		return errors.New("SOCKS listener must use loopback, for example 127.0.0.1:10866")
	}
	ap, err := netip.ParseAddrPort(raw)
	if err != nil || ap.Port() == 0 || port == "" {
		return errors.New("listen port must be between 1 and 65535")
	}
	return nil
}

func parseArgs(args []string) (options, error) {
	var o options
	o.tcp = "auto"
	fs := flag.NewFlagSet("soar-client", flag.ContinueOnError)
	fs.SetOutput(os.Stderr)
	fs.Usage = func() { fmt.Fprintln(os.Stderr, usage) }
	fs.StringVar(&o.zone, "zone", "", "Soar tunnel zone (e.g. t.example.com)")
	fs.StringVar(&o.pubkey, "pubkey", "", "base64 Ed25519 server public key")
	fs.StringVar(&o.listen, "listen", "", "loopback IP:port for the local SOCKS5 listener")
	fs.Func("resolver", "resolver address; repeatable and comma-separated (IP or IP:port)", func(value string) error {
		for _, part := range strings.Split(value, ",") {
			if strings.TrimSpace(part) == "" {
				continue
			}
			addr, err := normalizeResolver(part)
			if err != nil {
				return err
			}
			o.resolvers = append(o.resolvers, addr)
		}
		return nil
	})
	fs.BoolVar(&o.discover, "discover", false, "discover working resolvers automatically")
	fs.StringVar(&o.country, "country", "", "two-letter discovery country such as IR")
	fs.StringVar(&o.tcp, "tcp", "auto", "TCP/53 mode: auto, on, only or off")
	if err := fs.Parse(args); err != nil {
		return o, err
	}
	if fs.NArg() != 0 {
		return o, fmt.Errorf("unexpected argument %q\n%s", fs.Arg(0), usage)
	}
	if strings.TrimSpace(o.zone) == "" || strings.TrimSpace(o.pubkey) == "" || strings.TrimSpace(o.listen) == "" {
		return o, errors.New(usage)
	}
	return o, nil
}

func validate(o options) error {
	if o.zone != strings.ToLower(o.zone) || len(o.zone) > 253 || !strings.Contains(o.zone, ".") {
		return errors.New("use one lowercase ASCII tunnel zone, for example t.example.com")
	}
	for _, label := range strings.Split(strings.TrimSuffix(o.zone, "."), ".") {
		if label == "" || len(label) > 63 || strings.HasPrefix(label, "-") || strings.HasSuffix(label, "-") {
			return errors.New("invalid tunnel zone")
		}
		for _, ch := range label {
			if !(ch >= 'a' && ch <= 'z' || ch >= '0' && ch <= '9' || ch == '-') {
				return errors.New("tunnel zone must use ASCII lowercase letters, digits, dots and hyphens")
			}
		}
	}
	key, err := base64.StdEncoding.DecodeString(strings.TrimSpace(o.pubkey))
	if err != nil || len(key) != ed25519.PublicKeySize {
		return errors.New("server public key must be a base64-encoded 32-byte Ed25519 key")
	}
	if err := validateListen(o.listen); err != nil {
		return err
	}
	switch o.tcp {
	case "auto", "on", "only", "off":
	default:
		return errors.New("TCP mode must be auto, on, only or off")
	}
	country := strings.ToUpper(strings.TrimSpace(o.country))
	if country != "" && (len(country) != 2 || country[0] < 'A' || country[0] > 'Z' || country[1] < 'A' || country[1] > 'Z') {
		return errors.New("country must be a two-letter code such as IR, or empty")
	}
	if len(o.resolvers) == 0 && !o.discover {
		return errors.New("add at least one resolver or enable discovery")
	}
	return nil
}

func soarConfig(o options, key ed25519.PublicKey) soar.Config {
	return soar.Config{
		Zone:          o.zone,
		ServerKey:     key,
		Resolvers:     o.resolvers,
		TCP:           o.tcp,
		SafeQName:     101,
		MaxQName:      253,
		MaxAnswer:     1232,
		Hold:          500 * time.Millisecond,
		MaxInflight:   128,
		MaxPathWindow: 32,
		MaxStreams:    128,
		StreamWindow:  256 << 10,
		SendBuffer:    64 << 10,
		SessionIdle:   90 * time.Second,
		Discovery: soar.Discovery{
			Enabled:     o.discover,
			Country:     strings.ToUpper(strings.TrimSpace(o.country)),
			Want:        2,
			Concurrency: 2,
			Pace:        time.Second,
		},
	}
}

func reply(conn net.Conn, code byte) {
	_, _ = conn.Write([]byte{5, code, 0, 1, 127, 0, 0, 1, 0, 0})
}

// handle accepts a SOCKS5 CONNECT request and relays it through Soar.
func handle(ctx context.Context, local net.Conn, client *soar.Client) {
	defer local.Close()
	_ = local.SetDeadline(time.Now().Add(15 * time.Second))
	var hello [2]byte
	if _, err := io.ReadFull(local, hello[:]); err != nil || hello[0] != 5 || hello[1] == 0 {
		return
	}
	methods := make([]byte, int(hello[1]))
	if _, err := io.ReadFull(local, methods); err != nil {
		return
	}
	noAuth := false
	for _, method := range methods {
		if method == 0 {
			noAuth = true
		}
	}
	if !noAuth {
		_, _ = local.Write([]byte{5, 0xff})
		return
	}
	if _, err := local.Write([]byte{5, 0}); err != nil {
		return
	}
	var header [4]byte
	if _, err := io.ReadFull(local, header[:]); err != nil || header[0] != 5 || header[2] != 0 {
		return
	}
	if header[1] != 1 {
		reply(local, 7)
		return
	}
	var host string
	switch header[3] {
	case 1, 4:
		size := 4
		if header[3] == 4 {
			size = 16
		}
		raw := make([]byte, size)
		if _, err := io.ReadFull(local, raw); err != nil {
			return
		}
		host = net.IP(raw).String()
	case 3:
		var size [1]byte
		if _, err := io.ReadFull(local, size[:]); err != nil || size[0] == 0 {
			return
		}
		raw := make([]byte, int(size[0]))
		if _, err := io.ReadFull(local, raw); err != nil {
			return
		}
		host = string(raw)
		if strings.ContainsAny(host, "\x00\r\n") {
			reply(local, 8)
			return
		}
	default:
		reply(local, 8)
		return
	}
	var portBytes [2]byte
	if _, err := io.ReadFull(local, portBytes[:]); err != nil {
		return
	}
	port := binary.BigEndian.Uint16(portBytes[:])
	if port == 0 {
		reply(local, 2)
		return
	}
	// The negotiation deadline must not shorten a slow DNS tunnel dial.
	_ = local.SetDeadline(time.Time{})
	dialCtx, cancel := context.WithTimeout(ctx, 90*time.Second)
	remote, err := client.DialContext(dialCtx, "tcp", net.JoinHostPort(host, fmt.Sprint(port)))
	cancel()
	if err != nil {
		reply(local, 5)
		return
	}
	defer remote.Close()
	reply(local, 0)
	_ = local.SetDeadline(time.Time{})
	done := make(chan struct{})
	go func() {
		select {
		case <-ctx.Done():
			_ = local.Close()
			_ = remote.Close()
		case <-done:
		}
	}()
	var wg sync.WaitGroup
	wg.Add(1)
	go func() {
		defer wg.Done()
		_, err := io.Copy(remote, local)
		if half, ok := remote.(interface{ CloseWrite() error }); ok {
			_ = half.CloseWrite()
		}
		if err != nil {
			_ = remote.Close()
			_ = local.Close()
		}
	}()
	_, err = io.Copy(local, remote)
	if half, ok := local.(interface{ CloseWrite() error }); ok {
		_ = half.CloseWrite()
	}
	if err != nil {
		_ = remote.Close()
		_ = local.Close()
	}
	// If the origin ends its response while the app still holds its
	// upload open, close the local side so the tunnel stream is released.
	_ = local.Close()
	wg.Wait()
	close(done)
}

func serve(ctx context.Context, listener net.Listener, client *soar.Client) error {
	go func() { <-ctx.Done(); _ = listener.Close() }()
	var wg sync.WaitGroup
	defer wg.Wait()
	const maxSessions = 256
	slots := make(chan struct{}, maxSessions)
	for {
		local, err := listener.Accept()
		if err != nil {
			if ctx.Err() != nil {
				return nil
			}
			return err
		}
		select {
		case slots <- struct{}{}:
		default:
			_ = local.Close()
			continue
		}
		wg.Add(1)
		go func() {
			defer wg.Done()
			defer func() { <-slots }()
			handle(ctx, local, client)
		}()
	}
}

func run(args []string) error {
	opts, err := parseArgs(args)
	if err != nil {
		return err
	}
	if err := validate(opts); err != nil {
		return err
	}
	key, err := base64.StdEncoding.DecodeString(strings.TrimSpace(opts.pubkey))
	if err != nil || len(key) != ed25519.PublicKeySize {
		return errors.New("server public key must be a base64-encoded 32-byte Ed25519 key")
	}
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	client, err := soar.NewClient(soarConfig(opts, ed25519.PublicKey(key)))
	if err != nil {
		return err
	}
	defer client.Close()
	listener, err := net.Listen("tcp", opts.listen)
	if err != nil {
		return fmt.Errorf("local SOCKS port is unavailable: %w", err)
	}
	fmt.Printf("soar-client listening on %s\n", listener.Addr())
	return serve(ctx, listener, client)
}

func main() {
	if err := run(os.Args[1:]); err != nil {
		if errors.Is(err, flag.ErrHelp) {
			os.Exit(0)
		}
		fmt.Fprintln(os.Stderr, "soar-client: "+err.Error())
		os.Exit(1)
	}
}
