# gamepad-remapper

Turn one or several Linux input devices into one virtual gamepad.

You list the devices you want to read (a gamepad, a keyboard whose keys you use as
paddles, a mouse you use as a gyro) and say what each button and axis means. The
program grabs those devices and shows the kernel one new controller that follows the
[SInput](https://docs.handheldlegend.com/s/sinput) layout, which SDL-based games
understand.

This is a Rust rewrite of the idea behind sphaerophoria's Zig
[gamepad-remapper](https://github.com/sphaerophoria/gamepad-remapper), written as a
step by step tutorial. **Every commit is one step of the tutorial and can be built and
tried**, see the commit messages. The written walkthrough is on the portfolio blog.

## Quick start

```bash
cargo build --release

# 1. Find your pad and see what it says (press things):
ls /dev/input/by-id/
cargo run -- watch /dev/input/by-id/<your pad>-event-joystick

# 2. Copy configs/xbox-style.json, change "source" to your pad, and run:
cargo run --release -- my-config.json
```

Games now see a second controller called "Remapped Gamepad". The real pad is grabbed
while the program runs, so only the virtual one reacts.

### The window

```bash
cargo run --release -- gui my-config.json
```

Runs the same remapper and opens a window that draws the merged controller as it
moves: buttons light up, sticks and triggers follow, the gyro dot gets kicked. A
green dot per device says it is plugged in, a red one says it is not.

To change a button without editing JSON: **click it** in the window (it gets an orange
outline), then **press the key** you want for it on any of your devices. The window says
what it learned, with the name and the code, for example
`A (South) now follows BTN_SOUTH (key 0x130)`. **Save config** writes the result back to
your config file, **Reset** forgets what you changed and reads the file again.

### Permissions

The program needs to read your input devices and to write to `/dev/uhid`.
Input devices are usually fine. For `/dev/uhid` either install the rule in
`udev/` (then replug or `sudo udevadm trigger`):

```bash
sudo cp udev/70-gamepad-remapper.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

or, for one session, `sudo setfacl -m u:$USER:rw /dev/uhid`.

### No gamepad at hand?

```bash
mkdir -p /tmp/fakepads
cargo run --example fake_pad -- /tmp/fakepads/pad        # needs access to /dev/uinput
cargo run -- configs/fake-pad.json                       # in another terminal
```

The fake pad taps A and sweeps the left stick and left trigger. Give it a lifetime,
`... fake_pad -- /tmp/fakepads/pad 5`, to see unplug and replug handled.

## Config

See [configs/xbox-style.json](configs/xbox-style.json) (one pad) and
[configs/gamesir.json](configs/gamesir.json) (a pad whose paddles show up as a
keyboard and whose gyro shows up as a mouse, merged back into one controller).

* `"keys": [["BTN_SOUTH", "south"]]` when the device sends that key, press that button.
* `"axes": [["ABS_X", "lthumb_x"]]` an axis; add `, min, max` to say the range
  yourself (`["REL_X", "yaw_diff", 1023, -1023]`, a backwards range flips it).
* names are the kernel's, from `linux/input-event-codes.h`.

## Things that tripped me up

* The Linux Xbox driver reports the physical **X** button as `BTN_X`, which the kernel
  defines as `BTN_NORTH`, so by name the left button is "north". The Xbox config swaps
  them so X and Y end up where they are printed on the pad.
* A trigger rests at the *bottom* of the scale in the SInput report, not the middle.

## Tests

`cargo test` needs no hardware: the byte layouts, the config reader and the event
mapping are all checked without a device.

## Credits

The idea, the device layout and the SInput descriptor follow
[sphaerophoria's project](https://github.com/sphaerophoria/gamepad-remapper) and his
[stream playlist](https://www.youtube.com/playlist?list=PLT61q-YrtqAU). The code here is written from scratch.
MIT licensed.
