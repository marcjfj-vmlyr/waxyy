# waxyy

A mood-driven pixel-art record player, written in Rust.

The supplied 1196 × 1200 artwork is embedded as the authoritative interface
layer and displayed by Ratatui through Kitty's graphics protocol. Dynamic
elements are composited at fixed reference-image coordinates, so resizing the
terminal cannot change the turntable's proportions. Five palettes recolor the scene:
Calm, Focused, Energetic, Passionate, and Fever Dream.

Song titles use the embedded Geist Mono Regular face, matching the font
configured in the author's Kitty terminal. The WAXYY wordmark uses Geist Mono
Black Italic. Both font files remain licensed under the SIL Open Font License
included in `assets/fonts/LICENSE.txt`.

## Current UI

The current Fever Dream palette, with the live waveform, artist metadata,
progress-driven tonearm, and stepped volume control:

![Current Waxyy Fever Dream interface](assets/waxyy-ui-preview.png)

## Earlier animated visual

Visuals are in beta and subject to change with each iteration.

![Calm record player beta visual](assets/calm-visuals.gif)

## Run

Install a current Rust toolchain, then:

```sh
cargo run --release
```

For the complete command-line reference without entering the interactive UI:

```sh
cargo run -- --help
```

Run it directly in Kitty (not through a terminal multiplexer until graphics
passthrough has been configured). Interactive mode will clearly refuse other
terminals and terminal windows below 40 columns × 16 rows;
`--render-preview` works anywhere.

To export the exact design canvas without opening the interactive UI:

```sh
cargo run -- --render-preview /tmp/waxyy-preview.png
```

Append the reflected-light phase in radians to inspect one of the 108 quantized
light-bounce poses. The supplied record and label pixels stay in their exact
source positions; only the exposure of shading already authored into the
illustration changes. Optional song progress, volume, and mood (`1`–`5`) values
make it possible to inspect every dynamic state:

```sh
cargo run -- --render-preview /tmp/waxyy-spin.png 2.4 0.5 0.75 1
```

## Controls

- `1`–`5`: select a mood
- `M`: cycle moods
- `Space`: play/pause
- click the vinyl: play/pause
- `Left` / `Right`: seek backward/forward 10 seconds
- `N` or `Enter`: discover the next unheard track
- `B`: return to the previous record instantly
- `Up` / `Down`, mouse wheel, or the lower-right stepped level: volume
- `R`: retry the current mood catalog after an error
- `Q` / `Esc`: quit

The footer always shows the current transport, elapsed/total time, and catalog
state. WAXYY retries one transient Jamendo GET failure automatically, then
leaves the error visible with the `R` recovery path instead of silently
stalling.

Your selected mood and volume are restored from
`$XDG_STATE_HOME/waxyy/preferences` (or `~/.local/state/waxyy/preferences`).

## Jamendo configuration

Jamendo integration uses a client ID, not a checked-in credential. Put it in
your process environment when launching:

```sh
JAMENDO_CLIENT_ID=your_client_id cargo run --release
```

Never commit credentials or add them to this README.

Copy `.env.example` to `.env` and fill in only `JAMENDO_CLIENT_ID`; WAXYY does
not use a Jamendo client secret.

Jamendo's client secret and public client ID are different values. Catalog
queries require the public ID from the Jamendo developer portal; the secret is
reserved for OAuth flows and is never sent to the public tracks endpoint.
