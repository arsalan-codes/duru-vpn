//go:build !linux

package main

// Windows and other non-Linux platforms have no SO_MARK routing mark.
// There the TUN front-end (sing-box strict_route) already routes this
// process's own traffic directly by process name, so no socket mark is
// needed and a requested mark is a no-op instead of a build failure.
const socketMarkSupported = false

type markedSockets int

func (m markedSockets) BindToDevice(fd int) (string, error) {
	return "", nil
}
