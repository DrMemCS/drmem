# Included Drivers

This page lists the drivers that are part of DrMem. The **Name** column is
the value to use for `name` in a `[[driver]]` section of `drmem.toml`.
Each driver's configuration parameters and devices are documented in its
`README.md` (external drivers) or `drv_*.md` file (internal drivers) in
its source directory, and are also available through the GraphQL
`driverInfo` query.

### Internal Drivers

These drivers are always built into `drmemd`. They don't talk to any
hardware; they're building blocks for creating state and behavior inside
DrMem.

| Name | Description |
|------|-------------|
| counter | Counts events: the count increments each time `increment` goes from `false` to `true`, and `reset` sets it back to 0. |
| cycle | Conditionally generates a periodic sequence of values (e.g. a square wave) while enabled. |
| expression | Computes a value from the values of other devices, using the same expressions as logic blocks. |
| integrate | Accumulates (sums) the values applied to it and reports the running total. |
| latch | Switches an output to an alternate value when triggered and holds it until reset. |
| map | Maps ranges of integer indices to values. |
| memory | Settable devices that each hold one value. |
| timer | When triggered, the output becomes active for a configured amount of time. |

### External Drivers

These drivers talk to specific hardware or services. Each is enabled by
a `cargo` feature when building `drmemd`; the `all-drivers` feature
enables all of them. (See [Installing](INSTALLING.md).)

| Name | Feature | Description |
|------|---------|-------------|
| hue | `drmem-drv-hue` | Controls Philips Hue switches, dimmers, color bulbs, and groups through a Hue bridge. |
| ntp | `drmem-drv-ntp` | Monitors a local NTP server's state. |
| sump-gpio | `drmem-drv-sump` | Monitors and computes parameters for a sump pump using a custom, GPIO-based interface. |
| tplink | `drmem-drv-tplink` | Monitors and controls TP-Link (Kasa) outlets, switches, and dimmers on the local network. |
| weather-wu | `drmem-drv-weather-wu` | Obtains weather information from Weather Underground. |
