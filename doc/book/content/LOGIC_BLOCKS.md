# Logic Blocks

A *logic block* is a small program, written in `drmem.toml`, that runs
inside `drmemd`. It watches some devices, calculates values from them,
and sends the results as settings to other devices. Logic blocks are how
you tell DrMem what your system should *do*: run the fan when it's hot,
light the yard when there's motion after dark, or convert a temperature
to the units your dashboard wants.

This page starts with what logic blocks are good for and then becomes a
reference for creating and using them. If you'd rather learn by doing,
start with [Tutorial 2](TUTORIAL2.md) and come back here for the details.
The expression language is documented in the
[Logic Node Programming Guide](LN_GRAMMAR.md).

## Purpose and Benefits

Drivers connect DrMem to the outside world: each one knows how to talk to
one kind of hardware or service and publishes the result as devices.
Logic blocks connect the *devices* to each other. They hold the rules of
your installation -- "when this changes, set that" -- so the drivers don't
have to.

- **No code to write.** A block is a few lines of configuration. There is
  nothing to compile, and no driver to modify.
- **Drivers stay simple and reusable.** A driver doesn't know about any
  other driver. Policy lives in your configuration, not in the hardware
  code, so the same driver works in every installation.
- **Small, composable pieces.** A block reads devices and sets devices.
  Because the output of one block can be the input of another (or of a
  driver such as `timer`), complex behavior is built from blocks that each
  do one thing. The intermediate devices are real devices: they're visible
  to GraphQL clients, recorded by the backend like any other device, and
  can be used by other blocks.
- **Time and sun aware.** Expressions can use the date, the time of day,
  and the position of the sun (calculated from your latitude and
  longitude) without any extra drivers.
- **Efficient.** A block does nothing until something it depends on
  changes. It only wakes up for a time-of-day change in the shortest unit
  it actually uses, and it only sends a setting when the result is
  different from the last one it sent.
- **Safe.** The expression language has no loops, no side effects, and no
  I/O, so an expression can't run forever or touch anything but its
  outputs. Each block runs in its own task: if one has a problem, it logs
  an error and doesn't run, and the rest of DrMem keeps going.
- **Inspectable.** GraphQL can list the blocks, their inputs and outputs,
  and their expressions (see [Inspecting Blocks](#inspecting-blocks).)
- **Easy to repeat.** When you need the same block for several rooms or
  devices, a [template](#templates) generates them from one definition.

### When to Use Something Else

A logic block is *stateless*: its result depends only on the current value
of its inputs and the clock. It has no memory of earlier readings, can't
create devices, and can't talk to hardware.

- To remember something, store it in a device and read it back as an
  input. The internal drivers `memory`, `latch`, `counter`, `timer`,
  `cycle`, `map`, and `integrate` are the building blocks for this (see
  [Tutorial 4](TUTORIAL4.md) and [Included Drivers](DRIVER_TABLE.md).)
- To publish a calculated, read-only value as its own device, you can use
  the `expression` driver. It uses the same language as a logic block but
  its result is the value of a new device, instead of a setting sent to an
  existing one.
- To talk to hardware, or when the logic is too complex for expressions,
  write a driver. See the [Driver Tutorial](DRIVER_TUTORIAL.md).

## How a Logic Block Works

```
 input devices -----+
 clock (if used) ---+--> [ defs ] --> [ exprs ] --> changed? --> output devices
 sun (if used) -----+
```

1. **Start-up.** `drmemd` starts the logic blocks after all the drivers
   have registered their devices. Each block subscribes to its input
   devices, gets a channel to set each of its output devices, and compiles
   its `defs` and `exprs`. Each input device delivers its most recent
   value (if it has one) as soon as the block subscribes. If anything goes
   wrong, an error is logged and *that block* doesn't run.
2. **Wait.** The block sleeps until an event arrives: a new reading from
   one of its inputs, a tick of the clock (if an expression uses the
   time), or a solar update (if an expression uses the sun.)
3. **Evaluate.** The block remembers the latest reading of each input. It
   calculates all of its `defs` and then all of its `exprs`. An expression
   results in either a value or *no value* (see
   [Missing Values](#missing-values).)
4. **Send.** Each expression that has a value sends it to its output
   device, unless it's the same value that block last sent to that device.
   The sends for different expressions happen concurrently.
5. Go back to step 2.

Things that follow from this design:

- **The first evaluation happens when the first event arrives.** After a
  restart, a block has no memory of what it sent before, so the first
  value computed for each output is always sent, even if the device
  already holds that value.
- **Every event re-evaluates every expression.** If an input changes, the
  expressions that don't use it are evaluated, too; they just produce the
  same value as before, which is then suppressed.
- **Events are handled one at a time.** If two inputs change at nearly the
  same time, the block may be evaluated once with only one of the new
  values and then again with both. A block can briefly compute (and send)
  a value from a mix of old and new readings, so don't rely on two inputs
  changing atomically.
- **Chained blocks are asynchronous.** The output of one block reaches the
  next block as a reading from the backend, so downstream blocks react a
  moment later.
- **A block with no inputs only runs if it uses time or sun.** With no
  input devices and no built-in time or solar variables, there is nothing
  to wake the block up.
- **Changes to the configuration need a restart.** The configuration is
  read when `drmemd` starts.

## Defining a Logic Block

Each block is a `[[logic]]` entry in `drmem.toml`:

```toml
[[logic]]
name = "fan-control"
summary = "Runs the fan when it's hot"
inputs = { f = "demo:temp-f" }
defs = { hot = "{f} > 75.0" }
outputs = { fan = "demo:fan", status = "demo:status" }
exprs = [
    "{hot} -> {fan}",
    'if {hot} then "hot" else "ok" end -> {status}',
]
```

| Field     | Type            | Default  | Description |
|-----------|-----------------|----------|-------------|
| `name`    | string          | required | The block's name. It appears in the log (`logic{name="fan-control"}`) and in GraphQL, and `selName` selects by it. Use a unique, descriptive name. |
| `summary` | string          | none     | A short description of the block's purpose. GraphQL reports it as `description`. |
| `inputs`  | table           | empty    | Maps a *variable name* to the name of a device to read. |
| `defs`    | table           | empty    | Maps a *variable name* to an expression. Each is recalculated every time the block is evaluated and can be used in `exprs`. |
| `outputs` | table           | required | Maps a *variable name* to the name of a device to set. The device must be settable. At least one is required. |
| `exprs`   | array of string | required | The expressions to evaluate. Each has the form `EXPRESSION -> {OUTPUT}`. At least one is required. |

Device names have the form `path:name`, such as `demo:temp-f`: the
`prefix` of the driver that owns the device, a colon, and the device's own
name. A `[[logic]]` entry can instead contain only a `template` field; see
[Templates](#templates).

### Variables

The tables map short names to devices (`inputs`) or expressions (`defs`)
so expressions don't have to repeat long device names. In an expression,
`{name}` is the variable's current value.

| Table     | What the name refers to | Where it can be used |
|-----------|-------------------------|----------------------|
| `inputs`  | The most recent reading of a device. | `{name}` anywhere in a `defs` or `exprs` expression. |
| `defs`    | The result of the definition's expression. | `{name}` in `exprs` only. |
| `outputs` | A settable device. | After the arrow: `-> {name}`. Not readable in an expression. |

A variable name starts with a letter and may contain letters, digits, and
underscores. Names in `inputs` and `defs` share one namespace and must be
unique; `outputs` has its own. A name with a colon in it, like
`{local:hour}`, is a [built-in variable](#built-in-variables).

**Give every output exactly one expression.** Each entry in `outputs`
must be the target of one, and only one, expression in `exprs`. DrMem
doesn't check this when it loads the configuration, and when the counts
don't line up (an output with no expression, or two expressions for one
output) a value can be sent to the wrong device. If an output needs
different values in different situations, combine them in a single
expression with `if` or `coalesce()`.

### Definitions (`defs`)

A definition computes a value once and lets several expressions share it:

```toml
defs = { hot = "{f} > 75.0" }
```

- A definition can use `inputs` and the built-in variables. It can't use
  other definitions (or itself): `{other_def}` fails to compile with
  `variable 'other_def' is not defined`. Definitions are calculated in no
  particular order, so there's no way to chain them. To build on a value,
  put it in a device with one block and read it in another.
- A definition doesn't have an arrow; the result is the variable's value.
- If a definition has no value, its variable is "missing" for every
  expression that uses it (see [Missing Values](#missing-values).)

### Checks Made at Start-Up

These checks are made when the block starts. A block that doesn't pass is
reported as an error and doesn't run:

- `exprs` and `outputs` must each have at least one entry.
- A name can't be used in both `inputs` and `defs`.
- A device can only be listed once in `inputs` and once in `outputs`. (The
  same device may appear in both. Beware of feedback; see
  [Best Practices](#best-practices).)
- Every input device must exist, and every output device must exist and be
  settable.
- Each expression must compile: the syntax must be valid, every `{name}`
  must be defined, and the target of `->` must be an entry in `outputs`.

DrMem can't tell, at start-up, whether the *type* of an expression matches
the type of its output device. That's found when the first value is sent
(see [Types](#types).)

### Quoting in TOML

Expressions are TOML strings. When an expression contains double quotes
(for a string value), use a *literal* string, enclosed in single quotes, so
you don't have to escape them:

```toml
exprs = [
    "{hot} -> {fan}",                                    # basic string
    'if {hot} then "hot" else "ok" end -> {status}',     # literal string
]
```

A long expression can be split over several lines using a multi-line
literal string (`'''...'''`); whitespace between tokens is ignored.

## Writing Expressions

An expression computes a value from device readings, constants, the time,
and the position of the sun. In a block, each element of `exprs` has the
form:

```
EXPRESSION -> {OUTPUT}
```

This section summarizes the language. The
[Logic Node Programming Guide](LN_GRAMMAR.md) is the complete reference.

### Types

Values have one of five types. The same types are used by devices.

| Type    | Literals                                     | Notes |
|---------|----------------------------------------------|-------|
| boolean | `true`, `false`                              | Any case (`TRUE` works.) |
| integer | `10`, `-5`                                   | 32-bit, signed. A leading `-` is the unary minus operator; `-5` is folded into a literal. |
| float   | `1.5`, `-0.25`, `.5`, `1.`, `1.0e3`, `1e3`   | 64-bit. It needs a decimal point or an exponent; otherwise it's an integer. |
| string  | `"text"`                                     | No embedded quotes and no escape sequences. |
| color   | `#ff8000`, `#ff800080`, `#f80`, `#red`, `#4000K`, `#4000K@50%` | RGB(A), an SVG/CSS color name (any case), or a white color temperature (2000 to 6500 Kelvin) with an optional alpha. |

**The type of an expression must match the type of its output device.**
If it doesn't, the driver rejects the setting and DrMem logs
`driver rejected setting : incorrect type`. The most common cause is mixing
integers and floats: a float device needs a float, so write `2.0`, not
`2`, and use `{n} * 1.0` to convert an integer. Arithmetic with two
integers yields an integer; if either operand is a float, the result is a
float.

### Operators

From the lowest to the highest precedence (use parentheses to group):

| Operator | Operands | Result |
|----------|----------|--------|
| `or` | booleans | boolean; stops as soon as the answer is known |
| `and` | booleans | boolean; stops as soon as the answer is known |
| `=`, `<>`, `<`, `<=`, `>`, `>=` | numbers (any mix of int and float) or strings; `=` and `<>` also accept booleans | boolean. They can't be chained: use `and`. |
| `+`, `-` | numbers (booleans count as 0 and 1) | integer or float |
| `*`, `/`, `%` | numbers | integer or float. Integer division truncates; a zero divisor, or a `%` divisor that isn't positive, gives no value. |
| `not`, unary `-` | boolean (`not`) or number (`-`) | same type; applies to the single factor that follows it: `-{a} * 2` is `(-{a}) * 2` |

Operators of the same precedence group from the left: `10 - 3 - 2` is
`(10 - 3) - 2`, or 5. Use parentheses to group differently.

One trap: `not` binds tighter than the comparisons, so `not {a} = {b}` is
`(not {a}) = {b}`. Write `not ({a} = {b})` or `{a} <> {b}`.

### Conditionals and Functions

```
if CONDITION then A end
if CONDITION then A else B end
```

`CONDITION` must be a boolean. Without an `else`, a false condition has no
value (so nothing is sent.) Conditionals nest, as in
`if {x} > 90.0 then 2 else if {x} > 75.0 then 1 else 0 end end`.

| Function | Returns |
|----------|---------|
| `coalesce(A, B, ...)` | The first argument that has a value. |
| `blend(TOP, ..., BOTTOM)` | The colors composited using their alpha, top layer first. Layers with no value are skipped. |
| `with_alpha(COLOR, ALPHA)` | The color with a new alpha; `ALPHA` is a number from 0 (transparent) to 1 (opaque), either a float or an integer, and values outside the range are clipped. |
| `brightness(COLOR)` | The perceived brightness of a color as a float. `COLOR` can be any expression that has a color value. |

Keywords and function names are case-insensitive (`IF`, `Coalesce`, `NOT`,
`TRUE`.) Variable and built-in names inside braces are case-sensitive.

### Built-in Variables

Besides the devices in `inputs`, expressions can use values that DrMem
tracks itself. They are written `{category:field}`:

| Variable | Type | Value |
|----------|------|-------|
| `{local:F}` and `{utc:F}` where `F` is `second`, `minute`, `hour`, `day`, `month`, or `year` | integer | The time field in the local time zone of the machine running `drmemd` or in UTC. |
| `{local:DOW}`, `{utc:DOW}` | integer | Day of the week, 0 to 6. **Monday is 0.** |
| `{local:DOY}`, `{utc:DOY}` | integer | Day of the year, 0 to 364. Leap years are ignored. |
| `{local:SOM}`, `{local:EOM}` (and `utc`) | integer | Which occurrence (1 to 5) of the day of the week it is, counting from the start (`SOM`) or the end (`EOM`) of the month. |
| `{local:LY}`, `{utc:LY}` | boolean | `true` in a leap year. |
| `{solar:alt}` | float | Elevation of the sun in degrees. Negative is below the horizon. |
| `{solar:az}` | float | Azimuth of the sun in degrees (0 to 360.) |
| `{solar:dec}`, `{solar:ra}` | float | Declination and right ascension of the sun in degrees. |

The solar values are calculated from the top-level `latitude` and
`longitude` in `drmem.toml`. They're recalculated every 15 seconds, and
have no value until the first calculation, just after start-up. An
unknown `{category:field}` is a compile error (`unknown built-in`).

How often a block wakes up for the clock depends on the *shortest* time
unit used by any of its expressions or definitions:

| Uses | Evaluated |
|------|-----------|
| `second` | every second |
| `minute` | every minute |
| `hour` | every hour |
| `day`, `DOW`, `DOY`, `SOM`, `EOM` | every day (when the date changes) |
| `month` | every month |
| `year`, `LY` | every year |
| `{solar:...}` | every 15 seconds |

A block that uses `{local:hour}` is evaluated once an hour, plus whenever
its inputs change; it isn't evaluated every second. Mixing units is fine:
the block wakes up at the rate of the shortest one.

### Missing Values

An expression doesn't always have a value. A variable has no value until
its device has been read for the first time, the `solar` variables have no
value until the first solar update, a definition may have no value, and
some errors (such as dividing by zero) log a message and yield no value.

- A missing value makes the expression that uses it missing. **No setting
  is sent** for a missing expression, so the block quietly waits until it
  has what it needs.
- `coalesce()` skips missing values, so `coalesce({sensor}, 0.0)` supplies a
  default until the sensor reports.
- `or` and `and` can still produce a value when the other operand decides
  the answer: `true or <missing>` is `true` and `false and <missing>` is
  `false`.
- `blend()` treats a missing layer as transparent.
- `if` without a matching `else` is missing when the condition is false.

The compiler simplifies expressions that contain constants (for example,
`{a} + 0` is `{a}`, `60 * 60` is `3600`, and `if true then A end` is `A`.)
This can make an expression more defined than it looks: `{a} * 0` is 0
even if `{a}` has no value. An expression that is *never* able to produce
a value (such as `{a} / 0`) is reported with a warning at start-up.

## What Gets Sent

Each expression remembers the last value that its output device accepted
and only sends a setting when the new value is *different*. This has some
consequences:

- **The first value after start-up is always sent.** There's no previous
  value yet.
- **A value that's set by hand is only replaced when the block computes a
  different value than it last sent.** If you set a block's output device
  with GraphQL, the block won't put it back until the next time its result
  changes. If you want a device to be controlled by logic, don't set it
  by hand.
- **A rejected setting is retried.** If the driver rejects a setting (or
  can't be reached), the error is logged and the block doesn't remember the
  value. The next evaluation sends it again.
- **An adjusted setting isn't retried.** If a driver accepts a setting but
  reports a different value (for example, it clipped it to a valid range),
  DrMem logs a warning (`driver adjusted setting from X to Y`) and
  remembers the value the expression computed.
- **Order isn't guaranteed.** The expressions are sent concurrently, and
  not necessarily in the order they appear in `exprs`. Don't write blocks
  that depend on one setting arriving before another; put the second
  setting in a block that's triggered by the first.

## Patterns

The device names in these examples are made up; substitute your own. (The
`demo:` devices from [Tutorial 2](TUTORIAL2.md) are `memory` devices.)

### Convert Units

```toml
[[logic]]
name = "c-to-f"
inputs = { c = "demo:temp-c" }
outputs = { f = "demo:temp-f" }
exprs = ["{c} * 1.8 + 32.0 -> {f}"]
```

### Limit a Value

```toml
[[logic]]
name = "clamp"
inputs = { raw = "demo:level-raw" }
outputs = { pct = "demo:level" }
exprs = ["if {raw} > 100.0 then 100.0 else if {raw} < 0.0 then 0.0 else {raw} end end -> {pct}"]
```

### Share a Calculation Between Outputs

The `fan-control` block above calculates `hot` once and uses it in two
expressions. Use `defs` whenever a sub-expression is needed more than once.

### Schedule by Time of Day

```toml
[[logic]]
name = "weekday-morning"
summary = "True from 6:00 to 8:59 on weekdays"
outputs = { on = "demo:weekday-morning" }
exprs = ["{local:DOW} < 5 and {local:hour} >= 6 and {local:hour} < 9 -> {on}"]
```

This block has no `inputs` and uses `hour`, so it's evaluated once an
hour. Because only changed values are sent, `demo:weekday-morning` is
updated at most twice a day.

### React to the Sun

```toml
[[logic]]
name = "dark"
summary = "True when the sun is more than 6 degrees below the horizon"
outputs = { dark = "demo:dark" }
exprs = ["{solar:alt} < -6.0 -> {dark}"]
```

### Combine Devices (and Chain Blocks)

```toml
[[logic]]
name = "motion-light"
summary = "Starts the flood light timer when there's motion after dark"
inputs = { motion = "demo:motion", dark = "demo:dark" }
outputs = { enable = "demo:flood:enable" }
exprs = ["{motion} and {dark} -> {enable}"]
```

The `dark` input is the output of the previous block. Each block does one
simple thing and `demo:dark` can be used by other blocks and watched by
clients. See [Tutorial 3](TUTORIAL3.md).

### Fall Back When a Value Is Missing

```toml
[[logic]]
name = "best-temp"
inputs = { main = "demo:sensor-a", backup = "demo:sensor-b" }
outputs = { t = "demo:temp" }
exprs = ["coalesce({main}, {backup}, 0.0) -> {t}"]
```

### Select by Mode

```toml
[[logic]]
name = "lights"
inputs = { mode = "demo:mode", motion = "demo:motion" }
outputs = { on = "demo:lights" }
exprs = ['if {mode} = "away" then false else {motion} end -> {on}']
```

### Colors

```toml
[[logic]]
name = "lamp-color"
inputs = { overlay = "demo:overlay" }
outputs = { lamp = "demo:lamp" }
exprs = [
    "blend(with_alpha({overlay}, 0.5), if {solar:alt} < 0.0 then #ff8000 else #ffffff end) -> {lamp}",
]
```

The lamp is warm orange after sunset and white otherwise, with the color
from `demo:overlay` blended over it at half opacity. If `overlay` has no
value yet, `with_alpha()` has no value, `blend()` skips it, and the lamp is
just the base color.

## Templates

When several blocks differ only in a few values, a `[[logic]]` entry that
contains only a `template` is expanded when the configuration is loaded:

```toml
[[logic]]
template = { vars = { room = ["den", "kitchen"] }, body = '''
name = "motion-${room}"
inputs = { motion = "${room}:motion", dark = "demo:dark" }
outputs = { lamp = "${room}:lamp" }
exprs = ["{motion} and {dark} -> {lamp}"]
''' }
```

This is the same as writing two `[[logic]]` entries, one for each room.
Substitution is textual, and only `${name}` is replaced; the `{motion}`
and `{lamp}` placeholders are left for the expression compiler. The body
must provide `name`, `exprs`, and `outputs`. The rules are in
[Configuration](CONFIGURATION.md#templates) and a worked example is in
[Tutorial 5](TUTORIAL5.md).

## Inspecting Blocks

`drmemd --print-config` only shows drivers. To see what's running, ask the
GraphQL interface. The result includes blocks that were expanded from
templates, and blocks that failed to start:

```graphql
query {
  logicBlocks {
    name
    description
    inputs { name device }
    outputs { name device }
    defs { name expr }
    expr
  }
}
```

The query has two optional arguments. `selName` selects a block by name
and `selDevices` takes a list of device names and returns the blocks that
use any of them as an input or an output -- handy for answering "what's
changing `demo:fan`?":

```graphql
query {
  logicBlocks(selDevices: ["demo:fan"]) { name expr }
}
```

To watch a block work, subscribe to its output with `monitorDevice` and
change its inputs with the `setDevice` mutation. `deviceInfo(pattern:)`
shows the latest value of a device.

### Logging

Logic blocks write to `drmemd`'s log:

- At the default level, errors and warnings: a block that fails to start,
  settings that are rejected or adjusted, and expressions that can't be
  evaluated.
- With `-v`, each block announces itself when it starts, as
  `logic{name="fan-control"}: running`. A block that is listed by GraphQL
  but doesn't announce itself is the one that failed.
- With `-vv`, the compiled form of each definition and expression is
  logged. It's the *simplified* expression, so you can see what the
  compiler made of constants.

### Troubleshooting

| Log message | Cause |
|-------------|-------|
| `configuration doesn't define any expressions` / `...any outputs` | `exprs` or `outputs` is empty. |
| `'x' is defined in 'defs' and 'inputs' sections` | A variable name is used in both tables. |
| `device 'd' is defined more than once in 'inputs'` (or `'outputs'`) | One device is mapped to two variables. Use one variable. |
| `error mapping 'x' to 'demo:nope': item not found` | The device doesn't exist, or an *output* isn't settable. Check the spelling and the driver's prefix. |
| `parse error: variable 'z' is not defined` | An expression uses a name that isn't an input, a definition, or (after `->`) an output. A definition can't use other definitions. |
| `parse error: ...` | The expression isn't valid. The message includes the offending expression. |
| `parse error: unknown built-in: cat:fld` | `{cat:fld}` isn't one of the built-in variables. |
| `expression for out[N] never generates a value` | A warning: the expression is always empty, such as a division by a constant zero. (A definition that is always empty logs `expression '...' never generates a value`.) |
| `driver rejected setting : incorrect type` | The expression's type doesn't match the output device's type. |
| `driver adjusted setting from X to Y` | A warning: the driver changed the value (clipping, rounding, etc.). |
| `cannot compare ...`, `cannot add ...`, `IF condition didn't evaluate to boolean value`, ... | An operand has the wrong type. This is logged every time the expression is evaluated until the types are fixed. |

If a block isn't doing anything, check, in order: is it running (the log
with `-v`)? Do all of its inputs have a value (`deviceInfo`)? Does every
variable an expression uses have a value (see [Missing Values](#missing-values))?
Is the result different from the last value it sent?

## Best Practices

- **One owner per output.** A device can be used once in a block's
  `outputs`, but nothing stops *different* blocks from setting the same
  device -- they'd fight. Plan the flow of data so every output has a
  single owner, and don't set it by hand as well. Within a block, give
  every output exactly one expression.
- **Keep blocks small.** One block, one job. Put intermediate results in
  devices (a `memory` device is a fine variable) so blocks can share them
  and you can see them.
- **Avoid feedback.** A block can list the same device as an input and an
  output, and blocks can form loops through devices. But a block that
  keeps changing one of its own inputs (it adds 1 to a device and sets
  that same device, for example) is evaluated again after every change it
  makes. A loop is only quiet if the value eventually stops changing.
- **Be explicit about types.** Use `1.0` for float devices and `1` for
  integer devices, and convert with arithmetic when you need to
  (`{i} * 1.0`.)
- **Handle missing values on purpose.** Use `coalesce()` when a sensor may
  be offline, or `if ... else` to define the "no data" behavior.
- **Use `defs` for repeated sub-expressions**, and parentheses whenever
  operators of the same precedence are mixed.
- **Test with `memory` devices.** Replace a real sensor with a settable
  `memory` device and drive it through GraphQL.
- **Name blocks well.** The name is how you find the block in the log and
  in GraphQL.

### Limitations

- Blocks are stateless; remember things in devices.
- Definitions can't use other definitions, and expressions can't read
  output variables.
- There are no loops, user-defined functions, or string operations other
  than comparison. `+` doesn't join strings.
- Integers are 32 bits.
- The configuration is only read at start-up.

## See Also

- [Tutorial 2](TUTORIAL2.md): your first logic block.
- [Tutorial 3](TUTORIAL3.md): time, sun, and chaining blocks.
- [Tutorial 4](TUTORIAL4.md): the internal drivers used as building blocks.
- [Tutorial 5](TUTORIAL5.md): templates.
- [Logic Node Programming Guide](LN_GRAMMAR.md): the expression language.
- [Configuration](CONFIGURATION.md#logic): the `[[logic]]` section.
- [Included Drivers](DRIVER_TABLE.md): drivers whose devices blocks can read
  and set.
