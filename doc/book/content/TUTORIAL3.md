# Tutorial: Time, Sun, and Chaining Blocks

In [Tutorial 2](TUTORIAL2.md), logic blocks reacted to devices. Logic blocks can also react to the clock and to the position of the sun, and they can be chained together with drivers like the `timer` to build real behavior. In this tutorial we'll build the control for a yard's flood light that comes on when motion is detected after dark.

We don't have a motion sensor, so we'll fake one with a settable `memory` device. In a real installation, a driver for a real sensor would provide a device with the same type (boolean) and the rest of the configuration wouldn't change.

## Built-in Variables

Besides the devices listed in `inputs`, expressions can use some built-in variables. They're written with a category and a field, separated by a colon:

| Variables                                                           | Description                                                  |
|---------------------------------------------------------------------|--------------------------------------------------------------|
| `{local:hour}`, `{local:minute}`, `{local:second}`                  | Time of day in the local time zone of the machine running `drmemd`. |
| `{local:year}`, `{local:month}`, `{local:day}`                      | The date.                                                    |
| `{local:DOW}`                                                       | Day of the week, 0 to 6. **Monday is 0.**                    |
| `{utc:hour}`, `{utc:day}`, ...                                      | The same set of values, but in UTC.                          |
| `{solar:alt}`                                                       | The sun's elevation in degrees. It is negative when the sun is below the horizon. |
| `{solar:az}`                                                        | The sun's compass direction in degrees (0 to 360.)           |

The full list (day of year, leap years, "last Friday of the month", etc.) is in the [Logic Node Programming Guide](LN_GRAMMAR.md#built-in-variables).

The sun's position is calculated from the `latitude` and `longitude` at the top of `drmem.toml`, so be sure those are right for your location. Solar values are updated every 15 seconds.

A block is re-evaluated when one of its inputs changes. The time variables follow this rule, too, but they only trigger an evaluation when the *shortest* unit your expression uses changes. An expression that only uses `{local:hour}` is calculated once an hour, not once a second.

## Defining the Devices

Start with the devices we need. Create this `drmem.toml`:

```toml
latitude = 41.88
longitude = -87.63

[[driver]]
name = "memory"
prefix = "yard"
cfg = { vars = [
    { name = "motion", initial = false },
    { name = "dark", initial = false },
    { name = "night", initial = false },
    { name = "lamp", initial = "#ffffff" },
] }

[[driver]]
name = "timer"
prefix = "yard:flood"
cfg = { millis = 5000, enabled = true, disabled = false }
```

We now have `yard:motion` (our fake sensor), two booleans that logic blocks will calculate (`yard:dark` and `yard:night`), a color device named `yard:lamp`, and the timer's `yard:flood:enable` and `yard:flood:output`. The flood light would be connected to `yard:flood:output`. (We use a 5 second timer so we don't have to wait long. You'd probably want minutes.)

Notice the type of `yard:lamp`: `"#ffffff"` is a string that starts with `#` and has six hex digits so it's a *color* device (white.) See the [Configuration](CONFIGURATION.md#device-values-in-toml) chapter for the conventions.

## Blocks With No Inputs

A logic block doesn't have to have any `inputs`. If its expressions only depend on built-in variables, the block runs whenever they change.

```toml
[[logic]]
name = "dark"
summary = "True when the sun is well below the horizon"
outputs = { dark = "yard:dark" }
exprs = ["{solar:alt} < -6.0 -> {dark}"]

[[logic]]
name = "night"
summary = "True between 10 PM and 6 AM"
outputs = { night = "yard:night" }
exprs = ["{local:hour} >= 22 or {local:hour} < 6 -> {night}"]
```

The first block sets `yard:dark` to `true` when the sun is more than 6 degrees below the horizon (the end of civil twilight.) The second sets `yard:night` using the clock. Notice that it uses `or` (and `and`, `not`, are also available.) Both of these only send settings when the value changes, so `yard:night` will be updated twice a day.

Do you want the value to be true only on weekdays? Because Monday is 0, `{local:DOW} < 5` is true from Monday through Friday. You can combine conditions: `{local:DOW} < 5 and {local:hour} >= 6 and {local:hour} < 9` is true on weekday mornings between 6:00 and 8:59.

## Colors

Expressions can create and work with colors. Colors are written as `#RRGGBB` (with an optional alpha) and can also be color temperatures like `#4000K`. This block makes the lamp warm after sunset:

```toml
[[logic]]
name = "lamp-color"
summary = "Warm light after sunset"
outputs = { lamp = "yard:lamp" }
exprs = ["if {solar:alt} < 0.0 then #ff8000 else #ffffff end -> {lamp}"]
```

The type of the expression is a color so it's sent to a color device. Functions like `blend()` and `with_alpha()` let you combine and adjust colors; see the programming guide.

## Chaining Blocks and Drivers

Now let's turn on the light when motion is detected after dark. The timer's `enable` device starts the timer when it changes from `false` to `true`. A logic block can drive that:

```toml
[[logic]]
name = "motion-light"
summary = "Starts the flood light timer when there's motion after dark"
inputs = { motion = "yard:motion", dark = "yard:dark" }
outputs = { enable = "yard:flood:enable" }
exprs = ["{motion} and {dark} -> {enable}"]
```

This block is an example of how data flows through a DrMem system:

```
sun position -> [dark] -> yard:dark ------+
                                          +-> [motion-light] -> yard:flood:enable
yard:motion (the "sensor") ---------------+            |
                                                       v
                                      (timer driver) -> yard:flood:output
```

One logic block creates a value that is the input of another. This is a good way to build a system; each block is small and does one thing, and the intermediate devices (like `yard:dark`) are visible to GraphQL clients and other blocks.

Save the file and start `drmemd -v`. Use your GraphQL client to subscribe to the light:

```graphql
subscription {
  monitorDevice(device: "yard:flood:output") {
    stamp
    boolValue
  }
}
```

and, in another window, pretend there's motion:

```graphql
mutation {
  setDevice(name: "yard:motion", value: { bool: true }) {
    stamp
  }
}
```

If it's dark where you are (as far as the configured latitude and longitude are concerned), `yard:flood:output` becomes `true` and goes back to `false` 5 seconds later. If the sun is up, nothing happens because `{dark}` is `false`. You can check with:

```graphql
query {
  deviceInfo(pattern: "yard:dark") {
    history { lastPoint { boolValue } }
  }
}
```

(Want to see it work in daylight? Temporarily change `-6.0` to a large positive number like `90.0` and restart.)

To trigger the light again, you need to set `yard:motion` to `false` and then `true`: the timer needs to see the `enable` device go from `false` to `true` again. A real motion sensor does this by itself.

## Missing Values

You might wonder what happens to an expression if a value isn't available. For instance, `{solar:alt}` has no value for the first few moments after `drmemd` starts, and an input device may not have reported a reading yet. When *any* value an expression needs is missing, the expression has no result, and *no setting is sent*. The block quietly waits until it has what it needs.

There's a function that lets you supply a fall-back: `coalesce(A, B, ...)` returns the first argument that has a value. For example, `coalesce({sensor}, 0.0)` gives 0.0 until the sensor first reports.

## Summary

Logic blocks can use the time (`{local:...}` and `{utc:...}`) and the sun (`{solar:...}`) as inputs, and can be chained so the output of one block is the input of another or a driver like `timer`. Keep each block simple and let the data flow through devices.

In [Tutorial 4](TUTORIAL4.md), we'll look at the other internal drivers and build a small alarm system.
