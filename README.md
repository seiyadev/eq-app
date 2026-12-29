<p align="center">
  <img src="assets/icon.svg" width="128" alt="">
</p>

<h1 align="center">eqApp</h1>

<p align="center">A system-wide parametric EQ for macOS. Menu bar only, written in Rust.</p>

<p align="center">
  <img src="assets/screenshots/panel-light.png" width="360" alt="eqApp panel, light mode">
  <img src="assets/screenshots/panel-dark.png" width="360" alt="eqApp panel, dark mode">
</p>

I wanted to EQ my headphones through a USB DAC without running a full audio suite. eqApp does that: up to 32 bands (peak, low shelf, high shelf), a preamp, presets and an output switcher.

It can also search the [AutoEQ](https://github.com/jaakkopasanen/AutoEq) database, about 8,800 headphone measurements, and load a profile as a preset. AutoEQ and Equalizer APO `.txt` files work too, as long as they only use those three filter types.

The gray area behind the curve is a live spectrum of the audio after EQ. Below it, the panel lists the apps that are playing.

The interface is in English and Spanish.

## Install

Requires macOS 26 on Apple Silicon.

Build the DMG (see [Building](#building)), drag eqApp to Applications and open it. On first launch it asks for your password to install an audio driver, then for permission to capture system audio. Sound drops out for a second while the driver loads.

The app isn't notarized. If you got the DMG from someone else, macOS will block it until you click Open Anyway in System Settings → Privacy & Security.

> [!WARNING]
> Many USB DACs don't let macOS control their volume. eqApp sends them full-scale audio, so turn the DAC down before you put your headphones on.

To uninstall, choose Uninstall Driver… from the panel's … menu, then delete the app.

## How it works

```text
apps → virtual output → process tap → preamp → biquads → your DAC
       (driver)         (app)
```

macOS has no hook for modifying system audio, so eqApp installs a virtual output and makes it the default. The app captures whatever plays there with a Core Audio process tap, filters it and sends it to the real device. The microphone is never involved.

**Driver.** An `AudioServerPlugIn`, so it runs in user space, not in the kernel. It publishes a stereo device at 44.1 to 192 kHz and does no processing. The device is only visible while the app is running. If the app crashes, the driver hides it and macOS falls back to a real output about a second later.

**Clock drift.** The virtual device and your DAC run on different clocks. Even a tiny mismatch adds up until samples have to be dropped or repeated. An early build ignored this and was glitching badly within an hour. Now the tap and the DAC share a private aggregate device: the DAC is the master clock and Core Audio resamples the tap to follow it.

**Filters.** RBJ cookbook biquads in transposed direct form II, computed in 64-bit float. Swapping coefficients on a running filter clicks, so each change builds a second filter bank and crossfades to it over 30 ms.

**Audio thread.** No allocation, locks or I/O. The UI computes the coefficients and passes them over a lock-free queue.

**Spectrum.** The audio thread copies its output into a second queue. While the panel is open, the UI runs an FFT on it 30 times a second. Apps that bypass the system mixer, such as TIDAL in exclusive mode, aren't equalized and don't show up here.

**Volume.** eqApp doesn't have its own volume stage. The volume keys control the real device, or do nothing if the device has no software volume.

## Building

You need [Rust](https://rustup.rs) and the Xcode Command Line Tools.

```sh
scripts/build-dmg.sh    # writes target/bundle/eq-app.dmg
cargo test
```

`scripts/check-driver.sh` loads the built driver in a test host without installing it. Tests marked `#[ignore]` need the installed driver, real audio hardware or a network connection.

The app is in `app/` and the driver in `driver/`. Code comments are in Spanish.

## Privacy

Audio is processed in memory and never saved or sent anywhere. The only network requests go to GitHub, when you open the AutoEQ search. Presets are stored in `~/Library/Application Support/eq-app/presets.json`.

## License

[MIT](LICENSE)
