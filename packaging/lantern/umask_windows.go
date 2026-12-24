//go:build windows

package main

// Windows has no umask; the portable ZIP is extracted into a private
// folder and the data directory inherits its ACLs.
func restrictUmask() {}
