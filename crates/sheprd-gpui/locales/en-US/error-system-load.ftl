# Why reading a host's CPU and memory failed.

error-system-load-output = CPU and memory output was not understood.
error-system-load-remote = Could not read CPU and memory on this host.
# $system is the host's operating system name, as uname -s reports it, quoted.
error-system-load-unsupported = CPU and memory cannot be read on { $system } hosts.
error-system-load-bedside = Could not read this host's bedside daemon.
# $version is the protocol number the host's bedside daemon reports.
error-system-load-bedside-protocol = This host's bedside speaks protocol { $version }, which this Sheprd does not.
error-system-load-bedside-protocol-unknown = This host's bedside does not say which protocol it speaks.
error-system-load-bedside-unsupported = This host is not read through bedside.
