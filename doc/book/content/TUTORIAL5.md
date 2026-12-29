# Tutorial: Templates -- Many Instances from One Definition

Real installations repeat themselves. You have the same kind of sensor in every room, a light in every zone, a timer for each door. Writing a `[[driver]]` or `[[logic]]` section for every one of them is tedious and error-prone: if you find a mistake in one copy, you have to fix all the others.

**Templates** let you write the definition once and have `drmemd` generate as many instances as you need when it loads the configuration. This tutorial assumes you've done the earlier ones, especially [Tutorial 2](TUTORIAL2.md). (The complete rules are in the [Configuration](CONFIGURATION.md#templates) chapter.)

## A First Template

Here are three timers, one for each zone of a yard. Each has a different run time:

```toml
latitude = 41.88
longitude = -87.63

[[driver]]
template = { vars = { zone = ["front", "back", "garage"], ms = [300000, 600000, 120000] }, body = '''
name = "timer"
prefix = "lights:${zone}"
cfg = { millis = ${ms}, enabled = true, disabled = false }
''' }
```

A `[[driver]]` (or `[[logic]]`) entry whose *only* field is `template` is expanded when `drmemd` reads the configuration. The template has exactly two fields:

- **vars** defines the variables and the values they take.
- **body** is a block of TOML text. Each `${name}` in it is replaced by the variable's value. (We use a multi-line, literal string -- enclosed in `'''` -- so we don't have to worry about escaping quotes.)

Here, `zone` and `ms` are arrays of the same length. They're consumed *in parallel* ("zipped"): the first expansion uses `"front"` and `300000`, the second uses `"back"` and `600000`, and so on. The result is exactly the same as if you had written:

```toml
[[driver]]
name = "timer"
prefix = "lights:front"
cfg = { millis = 300000, enabled = true, disabled = false }

[[driver]]
name = "timer"
prefix = "lights:back"
cfg = { millis = 600000, enabled = true, disabled = false }

[[driver]]
name = "timer"
prefix = "lights:garage"
cfg = { millis = 120000, enabled = true, disabled = false }
```

You can check this. Run `drmemd --print-config` and it will show you the drivers after the templates have been expanded:

```shell
$ drmemd --print-config
...
Driver configuration:
    name: timer
    prefix: 'lights:front'
    cfg: {"disabled": Boolean(false), "enabled": Boolean(true), "millis": Integer(300000)}
...
```

(At the moment, `--print-config` only shows drivers. To see what an expanded `[[logic]]` template produced, use the `logicBlocks` GraphQL query.)

## How Substitution Works

- A **string** variable is inserted *as-is, without quotes*. That's why we wrote `prefix = "lights:${zone}"`: the quotes are in the body. You can use a string in the middle of another string, as we did here, or as part of a name: `name = "motion-${zone}"`.
- Any **other** value (integer, float, boolean, array, table) is inserted using its TOML notation. `millis = ${ms}` becomes `millis = 300000`. A float stays a float (`75.0`), which is important since DrMem distinguishes floats from integers.
- A placeholder that doesn't name a variable is left untouched, so a typo like `${zon}` shows up as an odd name rather than an error. Check the result with `--print-config` or the `deviceInfo` query.

The expanded text is parsed as the contents of **one entry**. This has a few consequences:

- Don't put `[[driver]]` or `[[logic]]` headers (or any `[table]` header) in the body. Use dotted keys (`cfg.millis = 1000`) or inline tables (`cfg = { millis = 1000 }`).
- The body must provide every required field of the entry. For a driver, that's `name` and `prefix`. For a logic block, it's `name`, `outputs`, and `exprs`.
- Every expansion must be valid by itself.

## Templates for Logic Blocks

Logic blocks are templated the same way. Suppose each zone has a motion sensor and we want a block for each that starts the zone's timer. First, the sensors (a `memory` driver standing in for real hardware), then a template for the blocks:

```toml
[[driver]]
name = "memory"
prefix = "sensors"
cfg = { vars = [
    { name = "front", initial = false },
    { name = "back", initial = false },
    { name = "garage", initial = false },
] }

[[logic]]
template = { vars = { zone = ["front", "back", "garage"] }, body = '''
name = "motion-${zone}"
summary = "Lights the ${zone} zone when there's motion"
inputs = { motion = "sensors:${zone}" }
outputs = { enable = "lights:${zone}:enable" }
exprs = ["{motion} -> {enable}"]
''' }
```

This creates `motion-front`, `motion-back`, and `motion-garage`. Note what is, and isn't, replaced: `${zone}` is replaced, but `{motion}` and `{enable}` -- the logic block's own variables, which have no dollar sign -- are left for the logic block to use. Because the braces in an expression don't begin with `$`, they don't conflict with the template's placeholders.

Start `drmemd -v`, set `sensors:back` to `true`, and `lights:back:output` turns on for 10 minutes. Only the back light; the others are unaffected. Use this to see what was generated:

```graphql
query {
  logicBlocks {
    name
    description
    inputs { name device }
    outputs { name device }
    expr
  }
}
```

Mixing is fine. A file can have templates and plain `[[driver]]` or `[[logic]]` entries in any combination. A template entry is replaced by its expansions in the same position in the file, so the order is preserved -- remember that drivers are started in order.

## Crossing Variables

What if the instances differ in two independent ways? Say each room gets two logic blocks: a "warm" and an "alarm" level, each with its own threshold. We want every room paired with every level. Give `vars` an **array of tables** instead of a table. Each table is zipped internally and the tables are combined as a *cross product*:

```toml
[[logic]]
template = { vars = [
    { room = ["kitchen", "bedroom", "garage"] },
    { level = ["warn", "alarm"], limit = [75.0, 90.0] },
], body = '''
name = "${room}-${level}"
inputs = { f = "room:${room}:temp-f" }
outputs = { flag = "room:${room}:${level}" }
exprs = ["{f} > ${limit} -> {flag}"]
''' }
```

The first table has three rooms. The second table has two *pairs*: `warn` goes with 75.0 and `alarm` goes with 90.0. The cross product of 3 rooms and 2 pairs produces six blocks (`kitchen-warn`, `kitchen-alarm`, `bedroom-warn`, ...), each with the correct limit. Variable names must be unique across all the tables.

Here's the complete configuration for these rooms. A template creates the devices, one `memory` instance per room (so each gets a `temp-c`, `temp-f`, `warn`, and `alarm` device); another converts Celsius to Fahrenheit (as in Tutorial 2); and the crossed template above creates the six threshold blocks:

```toml
latitude = 41.88
longitude = -87.63

[[driver]]
template = { vars = { room = ["kitchen", "bedroom", "garage"] }, body = '''
name = "memory"
prefix = "room:${room}"
cfg = { vars = [
    { name = "temp-c", initial = 20.0 },
    { name = "temp-f", initial = 68.0 },
    { name = "warn", initial = false },
    { name = "alarm", initial = false },
] }
''' }

[[logic]]
template = { vars = { room = ["kitchen", "bedroom", "garage"] }, body = '''
name = "${room}-c-to-f"
summary = "Converts the ${room} temperature to Fahrenheit"
inputs = { c = "room:${room}:temp-c" }
outputs = { f = "room:${room}:temp-f" }
exprs = ["{c} * 1.8 + 32.0 -> {f}"]
''' }

[[logic]]
template = { vars = [
    { room = ["kitchen", "bedroom", "garage"] },
    { level = ["warn", "alarm"], limit = [75.0, 90.0] },
], body = '''
name = "${room}-${level}"
inputs = { f = "room:${room}:temp-f" }
outputs = { flag = "room:${room}:${level}" }
exprs = ["{f} > ${limit} -> {flag}"]
''' }
```

That's 12 devices and 9 logic blocks from about 35 lines. Adding a fourth room means adding one word to each `room` list. Start `drmemd -v` and set `room:garage:temp-c` to 40.0. The garage's `temp-f` becomes 104.0 and both `room:garage:warn` and `room:garage:alarm` become `true`. The other rooms don't change. The device-name glob is handy for looking at the results:

```graphql
query {
  deviceInfo(pattern: "room:*:alarm") {
    deviceName
    history { lastPoint { boolValue } }
  }
}
```

## When a Template is Wrong

Templates are checked when `drmemd` starts, and any error stops it with a message that names the section and the position of the entry (counting from 0) that caused it. For example, if we misspell `prefix` in a driver template, each expansion lacks a required field:

```
config error: TOML parse error at line 4, column 1
  |
4 | [[driver]]
  | ^^^^^^^^^^
driver[0]: missing field `prefix`
```

Other common problems are:

- `vars` arrays of different lengths in the same table (`Mismatched array lengths in parallel group`). If you want every combination of two lists, put them in *separate* tables of an array. If you want them paired, they need the same length.
- Expanded text that isn't valid TOML. Look at the body and make sure each substituted value ends up in valid TOML syntax (for example, a string variable needs quotes in the body.)
- Two instances with the same name. Device names must be unique after expansion, so anything that identifies a device -- usually the `prefix` or the names in `outputs` -- has to come from a variable that's different for each expansion. DrMem won't necessarily warn you if they aren't: both instances start, but they share a single set of device names, so you only see one set of devices and the instances interfere with each other. If you have fewer devices than you expect, look for a `prefix` that doesn't change.

A final tip: when designing a template, first write one instance by hand and make sure it works. Then replace the parts that differ with `${...}` and move the values to `vars`.

## Summary

Templates generate many `[[driver]]` and `[[logic]]` entries from one definition: `vars` tables are zipped, arrays of `vars` tables are crossed, and `${name}` in the `body` is replaced by each value. Combined with the building blocks from [Tutorial 4](TUTORIAL4.md), a small configuration can describe a large installation.
