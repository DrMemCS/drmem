# Tutorial: Logic Blocks

In the [first tutorial](TUTORIAL.md), we covered the basics: building `drmemd`, configuring it, and interacting with it using GraphQL. Up to now, though, DrMem only did something when *we* set a device. In this tutorial, we'll add **logic blocks** so DrMem can make decisions on its own.

A logic block is a small task that runs inside `drmemd`. It:

1. watches one or more *input* devices,
2. calculates *expressions* whenever an input changes, and
3. sends the results as settings to one or more *output* devices.

Logic blocks are defined in `drmem.toml`, in `[[logic]]` sections, and they are started after all the drivers.

## Some Devices to Play With

Logic blocks work on devices, so we need some devices to read and set. The `memory` driver is perfect for experimenting. It creates settable devices which simply remember the last value they were given. Each device is defined by a name and an initial value; the type of the initial value determines the type of the device.

Create a new `drmem.toml` (or comment out the timer from the first tutorial):

```toml
latitude = 41.88
longitude = -87.63

[[driver]]
name = "memory"
prefix = "demo"
cfg = { vars = [
    { name = "temp-c", initial = 20.0 },
    { name = "temp-f", initial = 68.0 },
    { name = "fan", initial = false },
    { name = "status", initial = "unknown" },
] }
```

This instance creates four devices: `demo:temp-c` and `demo:temp-f` (floats), `demo:fan` (a boolean), and `demo:status` (a string). Notice that `20.0` and `20` are different: the first is a float and the second an integer. Pay attention to the types, since DrMem will refuse settings of the wrong type.

## Your First Logic Block

Let's have DrMem keep `demo:temp-f` in sync with `demo:temp-c`. Add this to the end of `drmem.toml`:

```toml
[[logic]]
name = "c-to-f"
summary = "Converts Celsius to Fahrenheit"
inputs = { c = "demo:temp-c" }
outputs = { f = "demo:temp-f" }
exprs = ["{c} * 1.8 + 32.0 -> {f}"]
```

The fields are:

- **name** identifies the block in logs and GraphQL queries.
- **summary** is an optional description for GraphQL clients.
- **inputs** maps a *variable name* to the name of a device to read. The variable name is what you use in expressions.
- **outputs** maps a variable name to the name of a device to set. At least one output is required.
- **exprs** is an array of expressions. Each one has the form `EXPRESSION -> {OUTPUT}` and sends the result of the expression to the device associated with that output variable.

In expressions, variables are enclosed in braces: `{c}`. Variable names must start with a letter and can contain letters, digits, and underscores. That's why we used `c` instead of `temp-c`: a device name can have dashes, but a variable name can't.

Start `drmemd -v`. You'll see a line showing `logic{name="c-to-f"}: running`. Use the GraphQL client to get the value of `demo:temp-f`:

```graphql
query {
  deviceInfo(pattern: "demo:temp-f") {
    deviceName
    history {
      lastPoint {
        floatValue
      }
    }
  }
}
```

It's still 68.0. Now set the Celsius temperature:

```graphql
mutation {
  setDevice(name: "demo:temp-c", value: { flt: 30.0 }) {
    stamp
  }
}
```

and repeat the first query. `demo:temp-f` is now 86.0. If you had a subscription open (`monitorDevice(device: "demo:temp-f")`), you would have seen the new value arrive the instant you made the setting.

A logic block recalculates its expressions every time one of its inputs changes. It won't evaluate an expression until it has a value for every variable the expression uses, so a block is quiet until its input devices have all reported at least once. (The `memory` driver reports its initial value when it starts, so we didn't notice.)

## Looking at Logic Blocks

You can ask DrMem what logic blocks are running:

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

The `logicBlocks` query has two optional arguments to narrow the results: `selName` selects a block by name and `selDevices` takes a list of device names and returns the blocks that use any of them as an input or output. That's handy when you wonder, "what is changing `demo:fan`?":

```graphql
query {
  logicBlocks(selDevices: ["demo:fan"]) {
    name
    expr
  }
}
```

## Conditions and Multiple Outputs

Expressions can compare values and make decisions. Add a second block that turns on a fan and reports a status when it's hot:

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

There are several new things in this block:

- A comparison (`{f} > 75.0`) produces a boolean, so `{hot} -> {fan}` sends `true` or `false` to the boolean `demo:fan` device.
- **defs** defines intermediate values. Here `hot` is calculated from the inputs each time they change, and can then be used in any of the expressions. This keeps you from repeating the same sub-expression everywhere. A definition can use the `inputs`, but not other definitions.
- A block can have several expressions (each with its own output.) They're all evaluated when something changes.
- `if CONDITION then A else B end` picks one of two values. The condition must be a boolean.
- This last expression contains double quotes. TOML wouldn't let us put them inside a basic (`"..."`) string without escaping, so we used a *literal* string, which is enclosed in single quotes.

Restart `drmemd` and try setting `demo:temp-c` to 10.0 and then to 30.0. You'll see `demo:fan` and `demo:status` change when the temperature crosses 75 degrees Fahrenheit (about 24 degrees Celsius). (Chained blocks work: setting `demo:temp-c` makes `c-to-f` set `demo:temp-f`, which wakes up `fan-control`.)

The complete language, including operators, functions like `coalesce()`, and colors, is described in the [Logic Node Programming Guide](LN_GRAMMAR.md).

## Things to Remember

- **The type of the expression must match the type of the output device.** `{f} > 75.0` is a boolean so it can only go to a boolean device. Mixing integers and floats in arithmetic produces a float (`{n} * 1.5`), but two integers produce an integer. If the types don't match, the device rejects the setting and DrMem logs an error.
- **A logic block only sends a setting when the value changes.** If an expression computes the same value twice in a row, the second one is suppressed.
- **Don't let two blocks control the same device.** A device may only be used once in a block's `outputs` (and once in its `inputs`), but nothing stops *different* blocks from fighting over a device. Plan the flow of data so each output has a single owner. In the same vein, don't set a device from GraphQL if a logic block is controlling it. Notice that the values you set by hand are only overwritten when the logic block's inputs change.
- **Logic blocks are started after all of the drivers**, so they can use any device defined by any `[[driver]]`.
- **Changes need a restart.** The configuration is only read when `drmemd` starts.

## When Things Go Wrong

If a logic block has a problem, `drmemd` logs an error and that one block doesn't run. The rest of DrMem keeps running. You'll see the problems at the default log level, so look at the log first. These are the common ones:

| Log message                                         | Cause                                                                        |
|-----------------------------------------------------|------------------------------------------------------------------------------|
| `error mapping 'x' to 'demo:nope': item not found`  | An input or output refers to a device that doesn't exist. Check the spelling of the device name and make sure the driver that creates it is defined (and has the prefix you expect.) |
| `parse error: variable 'z' is not defined`          | An expression uses a variable that isn't in `inputs`, `defs`, or `outputs`.   |
| `parse error: ...`                                  | The expression isn't valid. The message includes the offending expression.    |
| `driver rejected setting : incorrect type`          | The expression's result doesn't have the type of the output device.          |

Because a failed block is still listed by the `logicBlocks` query, check the log -- not just the query -- when a block isn't doing what you expect. Running with `-v` shows each block starting (`logic{name="c-to-f"}: running`); a block that isn't running is the one with the error.

## Summary

In this tutorial, we saw how a logic block reads devices, evaluates expressions, and controls other devices. We learned the `inputs`, `defs`, `outputs`, and `exprs` fields and how to inspect running blocks with GraphQL.

In [Tutorial 3](TUTORIAL3.md), we'll make logic blocks react to the time of day and the position of the sun.
