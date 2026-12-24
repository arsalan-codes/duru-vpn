//go:build !windows

package main

import "syscall"

// Keep the data directory (device ID, cached config, logs) private.
func restrictUmask() {
	syscall.Umask(0077)
}
