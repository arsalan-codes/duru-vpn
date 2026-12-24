//go:build linux

package main

import "golang.org/x/sys/unix"

// socketMarkSupported reports whether SO_MARK routing marks exist on
// this platform. The linux build tag also covers Android (GOOS=android
// implies the linux tag), where the same mark keeps Psiphon's own
// sockets out of Duru VPN's TUN so they cannot loop back into it.
const socketMarkSupported = true

type markedSockets int

func (m markedSockets) BindToDevice(fd int) (string, error) {
	return "", unix.SetsockoptInt(fd, unix.SOL_SOCKET, unix.SO_MARK, int(m))
}
