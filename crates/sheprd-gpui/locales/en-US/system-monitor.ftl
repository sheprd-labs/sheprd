# The System monitor tab: everything a device's bedside daemon tracks,
# and the rich tooltip over a device's load.

# The tab's heading. $host is the device's name.
system-monitor-title = System monitor · { $host }
system-monitor-no-workspace = Open a workspace to show the system monitor.
system-monitor-too-many-tabs = Too many tabs are open to show the system monitor.
# Under the heading: $os is the system's name, $cpu the processor's model
# (may be empty), $cores how many logical CPUs, $uptime how long it has
# been up ("3d 4h"), $version bedside's version.
system-monitor-about = { $os } · { $cpu } · { $cores ->
    [one] 1 core
   *[other] { $cores } cores
} · up { $uptime } · bedside { $version }
# The header's line: $about is what the host is, then its load averages.
system-monitor-about-load = { $about } · load { $one } { $five } { $fifteen }
# For a device without bedside: what Sheprd samples itself.
system-monitor-about-sampled = { $cores ->
    [one] 1 core
   *[other] { $cores } cores
} · up { $uptime }
system-monitor-about-cores = { $cores ->
    [one] 1 core
   *[other] { $cores } cores
}
system-monitor-os-linux = Linux
system-monitor-os-macos = macOS
system-monitor-os-windows = Windows
system-monitor-os-other = Another system
system-monitor-waiting = Waiting for this device's first sample…
system-monitor-no-bedside = Run bedside on this device to see its history, every core, disks, network, sensors, power, processes, ports, agents, jobs and alerts here.
system-monitor-unlinked = This device's bedside connection is down; the tables come back when it reconnects.

# The span picker.
system-monitor-span-live = Live
system-monitor-span-hour = 1 hour
system-monitor-span-day = 1 day
system-monitor-span-week = 1 week
# $span is a span from the picker.
system-monitor-reading-span = Reading { $span } of history…
system-monitor-reading = Reading…
# $error says why an answer failed.
system-monitor-failed = Could not read this: { $error }
# A reading the device did not report.
system-monitor-none = –

# Section headings.
system-monitor-section-cpu = CPU
system-monitor-section-memory = Memory
system-monitor-section-gpu = GPUs
system-monitor-section-disks = Disks
system-monitor-section-network = Network
system-monitor-section-sensors = Sensors
system-monitor-section-power = Power and energy
system-monitor-section-battery = Battery

# Graph titles.
system-monitor-chart-cpu = Usage
system-monitor-chart-cores = Each core
system-monitor-chart-load = Load average
system-monitor-chart-memory = Memory
system-monitor-chart-swap = Swap
# $disk is a block device's name, such as nvme0n1.
system-monitor-chart-disk = Disk { $disk }
# $interface is a network interface's name, such as eth0.
system-monitor-chart-network = Interface { $interface }
system-monitor-chart-temperatures = Temperatures
system-monitor-chart-fans = Fans
system-monitor-chart-power = Power
system-monitor-chart-battery = Charge
system-monitor-chart-battery-power = Battery power

# Legend entries.
system-monitor-line-total = Total
system-monitor-line-busiest = Busiest core
system-monitor-line-one-minute = 1 min
system-monitor-line-five-minutes = 5 min
system-monitor-line-fifteen-minutes = 15 min
system-monitor-line-used = Used
system-monitor-line-cache = Cache
system-monitor-line-compressed = Compressed
system-monitor-line-swap = Swap used
system-monitor-line-busy = Busy
system-monitor-line-video-memory = Video memory
system-monitor-line-temperature = Temperature
system-monitor-line-power = Power
system-monitor-line-read = Read
system-monitor-line-write = Write
system-monitor-line-received = Received
system-monitor-line-sent = Sent
system-monitor-line-charge = Charge
system-monitor-line-time-left = Time left

# $free and $size are sizes, such as "42 GB".
system-monitor-filesystem-free = { $free } free of { $size }
# $energy is an amount such as "12 Wh", $span how long the graphs reach.
system-monitor-energy = { $energy } used over { $span }
# $cost is the price in bedside's currency, such as "$0.42".
system-monitor-energy-cost = { $energy } used over { $span }, about { $cost }

# Units. $value, $size, $rate and $energy are numbers already formatted.
system-monitor-percent = { $value }%
system-monitor-megabytes = { $size } MB
system-monitor-rate-kilobytes = { $rate } KB/s
system-monitor-rate-megabytes = { $rate } MB/s
system-monitor-rate-gigabytes = { $rate } GB/s
system-monitor-celsius = { $value } °C
system-monitor-rpm = { $value } rpm
system-monitor-watts = { $value } W
system-monitor-watt-hours = { $energy } Wh
system-monitor-kilowatt-hours = { $energy } kWh
# A job's CPU use, in cores, such as "2.5 cores".
system-monitor-cores = { $cores } cores

# Tables.
system-monitor-processes = Top processes
system-monitor-ports = Listening ports
system-monitor-ports-none = Nothing is listening.
system-monitor-agents = Coding agents
system-monitor-agents-none = No coding agent is running.
system-monitor-jobs = Jobs
system-monitor-jobs-none = No job is running.
system-monitor-alerts = Alerts
system-monitor-alerts-none = No alerts lately.
# A sortable column's heading while the rows are sorted by it.
system-monitor-sorted = { $column } ▾
system-monitor-column-pid = PID
system-monitor-column-cpu = CPU
system-monitor-column-memory = Memory
system-monitor-column-user = User
system-monitor-column-command = Command
system-monitor-column-protocol = Proto
system-monitor-column-address = Address
system-monitor-column-program = Program
system-monitor-column-agent = Agent
system-monitor-column-state = State
system-monitor-column-started = Started
system-monitor-column-doing = Working on
system-monitor-column-job = Job
system-monitor-agent-working = Working
system-monitor-agent-waiting = Waiting
system-monitor-agent-recent = Recent
system-monitor-alert-active = Active
system-monitor-alert-cleared = Cleared

# The rich tooltip's line labels.
system-monitor-tip-cpu = CPU
system-monitor-tip-cores = Cores
system-monitor-tip-load = Load
system-monitor-tip-memory = Memory
system-monitor-tip-swap = Swap
system-monitor-tip-gpu = GPU
system-monitor-tip-disk = Home
system-monitor-tip-volumes = Volumes
system-monitor-tip-network = Network
system-monitor-tip-sensors = Sensors
system-monitor-tip-power = Power
system-monitor-tip-battery = Battery
system-monitor-tip-agents = Agents
system-monitor-tip-open = Click for the system monitor
# A text tooltip's line: $label, then what it says.
system-monitor-tip-labelled = { $label }: { $text }
# $percent is a share such as "42%"; $cores how many logical CPUs.
system-monitor-tip-cpu-value = { $percent } of { $cores ->
    [one] 1 core
   *[other] { $cores } cores
}
system-monitor-tip-load-value = { $one } · { $five } · { $fifteen }
# $used, $total and $available are sizes such as "6.8 GB".
system-monitor-tip-memory-value = { $used } of { $total } · { $available } available
system-monitor-tip-swap-value = { $used } of { $total }
system-monitor-tip-video-memory = { $used } of { $total }
# $mount is where a filesystem is mounted; $free and $size are sizes.
system-monitor-tip-volume = { $mount } { $free } free of { $size }
# $received and $sent are rates such as "1.2 MB/s".
system-monitor-tip-network-value = ↓ { $received } ↑ { $sent }
# $sensor names the hottest sensor, $temperature its reading.
system-monitor-tip-hottest = hottest { $sensor } { $temperature }
# $speed is the fastest fan's, such as "1200 rpm".
system-monitor-tip-fan = fan { $speed }
system-monitor-tip-power-cpu = CPU { $power }
system-monitor-tip-power-total = machine { $power }
# $charge is a share such as "80%"; $left how long it lasts (may be empty).
system-monitor-tip-battery-value = { $charge } on battery { $left }
system-monitor-tip-battery-charging = { $charge } plugged in { $left }
# The tooltip's pills: coding agents working, and waiting for their user.
system-monitor-tip-working = { $count } working
system-monitor-tip-waiting = { $count } waiting
system-monitor-tip-agents-value = { $working } working · { $waiting } waiting
system-monitor-tip-jobs = { $jobs ->
    [one] 1 job running
   *[other] { $jobs } jobs running
}
system-monitor-tip-alerts = { $alerts ->
    [one] 1 alert
   *[other] { $alerts } alerts
}

## Sensors, grouped as bedside's sensors box groups them.

system-monitor-sensor-group-cpu = cpu
system-monitor-sensor-group-gpu = gpu
system-monitor-sensor-group-soc = soc
system-monitor-sensor-group-memory = memory
system-monitor-sensor-group-drives = drives
system-monitor-sensor-group-battery = battery
system-monitor-sensor-group-fans = fans
system-monitor-sensor-group-board = board
system-monitor-sensor-group-power = power
system-monitor-sensor-group-other = other
system-monitor-sensor-group-voltage = voltage
system-monitor-sensor-group-current = current
# A group header's note when $hidden of its readings do not fit.
system-monitor-sensors-more = +{ $hidden }
# As above for temperatures; $max is the group's hottest, such as "100°C".
system-monitor-sensors-more-max = +{ $hidden } max { $max }
system-monitor-sensors-none = No sensors are readable on this host.

## A graph's corner and its readout under the pointer.

# The span's lowest and highest reading of the graph's first line.
system-monitor-graph-range = { $low } – { $high }
system-monitor-graph-now = now
# $span is how long ago, such as "12m".
system-monitor-graph-ago = { $span } ago
