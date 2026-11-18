# drmem-drv-expression

An expression device is a driver that computes a value from the
values of other devices. The driver creates one read-only device,
`output`. Whenever any of the input devices is updated, the expression
is re-evaluated and, if it yields a value, the result is written to the
backend storage. Every evaluation is reported -- even if the new value
is the same as the old.

The expression uses the same syntax as the expressions in logic
blocks (without the `-> {target}` portion) so it can also use the
time-of-day (`{utc:hour}`, `{local:minute}`, ...) and solar
(`{solar:alt}`, `{solar:az}`, ...) built-in values.

## Configuration

The configuration parameters for this driver are:

- `vars` is a map. Each key is a variable name that can be used in
  the expression and each value is the full name of the device to be
  read. The map can be omitted if the expression only uses built-in
  values.
- `expr` is a string containing the expression. A variable is
  referenced by enclosing its name in curly braces (e.g. `{temp}`).
- `units` is an optional string specifying the engineering units of
  the `output` device.

The expression is compiled when the driver starts, so syntax errors
and references to undefined variables prevent the driver from starting.

NOTE: the devices in `vars` must already exist so an `expression` driver
must be defined *after* the drivers that provide its input devices in
the configuration file. The expression isn't evaluated to a value until
all the variables it uses have been read (or, for built-in values, are
available.)

## Example

```toml
[[driver]]
name = "weather"
prefix = "weather"
cfg = { ... }

[[driver]]
name = "expression"
prefix = "temp-f"
cfg.vars.temp = "weather:temperature"
cfg.expr = "{temp} * 1.8 + 32.0"
cfg.units = "°F"
```

## Devices

The driver creates this device:

| Base Name | Type    | Units | Comment                                                                       |
|-----------|---------|-------|-------------------------------------------------------------------------------|
| output    | VALUE, RO | `units` config | Gets updated every time the expression is evaluated and yields a value. |

## History

Added in v0.8.0.
