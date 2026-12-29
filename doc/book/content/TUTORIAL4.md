# Tutorial: Building Blocks -- the Internal Drivers

Every instance of `drmemd` has a set of small drivers built in. They don't talk to hardware; they're building blocks. When combined with logic blocks, they let you create useful behavior without writing any code. In this tutorial, we'll look at each one and then use several of them to build a high-temperature alarm.

This tutorial assumes you've done [Tutorial 2](TUTORIAL2.md) and [Tutorial 3](TUTORIAL3.md).

## The Internal Drivers

| Driver      | Devices (base names)                                           | What it does |
|-------------|----------------------------------------------------------------|--------------|
| `memory`    | one settable device per entry in `vars`                        | Holds a value. It's a variable. |
| `timer`     | `enable`, `output`                                             | When `enable` goes `false` to `true`, `output` is active for `millis` milliseconds. |
| `cycle`     | `enable`, `output`                                             | While `enable` is true, `output` steps through a list of values at a fixed rate. |
| `latch`     | `trigger`, `reset`, `output`                                   | Remembers that `trigger` went true until it's reset. |
| `counter`   | `increment`, `reset`, `count`                                  | Counts `false` to `true` transitions of `increment`. |
| `map`       | `index`, `output`                                              | Translates ranges of integers into values. |
| `integrate` | `data`, `reset`, `sum`                                         | Adds up every value it's given. |

Each driver's complete documentation is available through GraphQL (`driverInfo(name: "latch") { description }`). The inputs (the "settable" devices) are meant to be driven by logic blocks or GraphQL clients. The outputs are read-only.

Notice that they all follow the same pattern: an input device receives settings and an output device reports the result. Since a logic block can read any device and set any settable device, they can be wired together in any way you like.

## Our Alarm

We'll monitor a temperature and do four things:

1. Translate the temperature into a status: "normal", "warm", or "hot". (`map`)
2. Remember that it got too hot, even if the temperature drops later. (`latch`)
3. Count how many times the alarm trips. (`counter`)
4. Flash a red lamp while the alarm is tripped. (`cycle`)

### The Drivers

Create this `drmem.toml`. The first driver holds the temperature (we'll set it by hand in place of a real sensor) and the rest are the building blocks:

```toml
latitude = 41.88
longitude = -87.63

[[driver]]
name = "memory"
prefix = "house"
cfg = { vars = [{ name = "temp-f", initial = 70.0 }] }

[[driver]]
name = "map"
prefix = "house:level"
cfg = { initial = 0, default = "unknown", values = [
    { start = 0, value = "normal" },
    { start = 1, value = "warm" },
    { start = 2, end = 3, value = "hot" },
] }

[[driver]]
name = "latch"
prefix = "house:alarm"
cfg = { enabled = true, disabled = false }

[[driver]]
name = "counter"
prefix = "house:alarm-count"

[[driver]]
name = "cycle"
prefix = "house:flasher"
cfg = { millis = 500, disabled = "#000000", enabled = ["#ff0000", "#000000"] }
```

Here's what each configuration means:

- The **map** driver converts an integer, `house:level:index`, to the value in `house:level:output`. Each entry in `values` has a `start`, an optional (inclusive) `end`, and a `value`. Index 0 is "normal", 1 is "warm", and 2 through 3 are "hot". Any other index produces the `default` ("unknown".) The entries can't overlap and all the values (including the default) must have the same type.
- The **latch** driver's `enabled` and `disabled` are the values of `house:alarm:output` when the latch is tripped and when it's idle. Here it's a boolean, but it can be any type.
- The **counter** doesn't have any configuration so it doesn't need a `cfg`. Every time `house:alarm-count:increment` goes from `false` to `true`, `house:alarm-count:count` goes up by one.
- The **cycle** driver's `enabled` is a *list* of values. When `house:flasher:enable` is `true`, `house:flasher:output` steps through the values, moving to the next one every `millis` milliseconds and starting over at the beginning. When it's set to `false`, the output goes to `disabled`. Two values -- red and black -- is a flashing lamp with a one second period. (A list like `[true, false, false, false]` creates a duty cycle of 25%.)

### The Logic Blocks

Now wire them together:

```toml
[[logic]]
name = "classify"
summary = "Classifies the temperature"
inputs = { f = "house:temp-f" }
outputs = { idx = "house:level:index" }
exprs = ["if {f} > 90.0 then 2 else if {f} > 75.0 then 1 else 0 end end -> {idx}"]

[[logic]]
name = "trip"
summary = "Trips the alarm latch when it's too hot"
inputs = { f = "house:temp-f" }
outputs = { trigger = "house:alarm:trigger" }
exprs = ["{f} > 90.0 -> {trigger}"]

[[logic]]
name = "alarm-actions"
summary = "Reacts when the alarm latch trips"
inputs = { tripped = "house:alarm:output" }
outputs = { inc = "house:alarm-count:increment", flash = "house:flasher:enable" }
exprs = ["{tripped} -> {inc}", "{tripped} -> {flash}"]
```

The `classify` block picks an index with nested conditionals (the `else` part of the first `if` is another complete `if ... end`.) The `trip` block feeds the latch. The `alarm-actions` block listens to the *latch's output* and starts the counter and the flasher; it's the same value sent to two different outputs.

### Trying It

Start `drmemd -v` and monitor a few devices in one GraphQL client window:

```graphql
subscription {
  monitorDevice(device: "house:flasher:output") {
    stamp
    colorValue
  }
}
```

In another window, raise the temperature:

```graphql
mutation {
  setDevice(name: "house:temp-f", value: { flt: 80.0 }) {
    stamp
  }
}
```

Look at `house:level:output`. It will be "warm". (You can look at any device with `deviceInfo(pattern: "house:**")`.) Now set the temperature to 95.0. These things happen:

- `house:level:output` becomes "hot".
- `house:alarm:output` becomes `true` since the latch trips.
- `house:alarm-count:count` becomes 1.
- The subscription starts reporting `[255, 0, 0]` and `[0, 0, 0]` twice a second.

Now set the temperature back to 70.0. The level goes to "normal" but the latch is *still tripped* and the lamp keeps flashing. That's what a latch is for: the alarm stays until someone acknowledges it. To acknowledge it, pulse the latch's `reset` device by setting it to `true` and then `false`:

```graphql
mutation {
  ack: setDevice(name: "house:alarm:reset", value: { bool: true }) {
    boolValue
  }
  done: setDevice(name: "house:alarm:reset", value: { bool: false }) {
    boolValue
  }
}
```

The latch is now idle again, the lamp stops, and the count remains at 1. To trip the alarm again, the trigger has to see another `false` to `true` transition. Since we already lowered the temperature, set it to 95.0 again and the count goes to 2. (If you reset the latch while the temperature is still above 90, the trigger never went `false`, so you would need to lower the temperature and raise it again.)

## Things to Remember

- Many of these drivers act on *transitions* (`false` to `true`), not on levels. The logic block that sets them only sends a setting when its result changes, and that's usually exactly what you want.
- The drivers don't have any persistence with the simple backend. After a restart, everything starts at its initial state (the count is 0, the latch is idle.) With the redis backend, devices have history.
- A driver's documentation lists its devices and configuration. Use GraphQL (`driverInfo`) or the [list of included drivers](DRIVER_TABLE.md).

## Summary

The internal drivers are simple building blocks -- variables, timers, latches, counters, cyclers, and lookup tables -- and logic blocks are the glue. If you find yourself writing the same combination of blocks for many rooms or zones, [Tutorial 5](TUTORIAL5.md) shows how to use templates so you write it once.
