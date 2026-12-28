# Building astraOS

`.github/workflows/build.yml` does all of this on a plain Ubuntu machine; it is the reference when something here is unclear.

## Only the desktop

Rust 1.100 is enough, on Linux and macOS. `tools/look.sh` runs the desktop without a screen, follows a small script (`tools/look.txt` is an example) and takes pictures.

```sh
tools/look.sh                                # build/look/*.png
cargo build --release -p lyra                # what runs apps, and the tool that packs them (apkg)
target/release/apkg check apps/notes         # reads an app and tells what is wrong
```

## The whole system

Needs Linux or macOS with Python 3, Rust, `xorriso`, `clang`, `lld`, `llvm`, and for Miria's engines `zig`, `cmake` and `ninja`. About 25 GB of room.

1. **FreeTNU**, the kernel and the ground of the system, in the version that `image/freetnu.txt` names (a tag of FreeTNU; one that begins with `base-` is that version with something that astraOS needs already). It lies in `freetnu/` (or anywhere else, with `FREETNU=path`).

   ```sh
   git clone --recurse-submodules -b "$(cat image/freetnu.txt)" https://github.com/tnuproject/freetnu
   make -C freetnu limine kernel userland kmods
   ```

2. **Packages** by others (drivers, Wine, the engine of the browser…) from [universev2](https://github.com/tnuproject/universev2). `image/packages.txt` names them.

   ```sh
   python3 tools/universe.py
   ```

3. **Our programs**, for the system. Rust's standard library for it is fetched into `toolchain/`; nothing is installed.

   ```sh
   cargo fetch --locked
   cargo build --release -p lyra
   sh tools/miria.sh
   tools/build.sh -p astrad -p lyra -p guest -p link
   tools/build.sh desktop
   ```

4. **The image.** The version comes from `Cargo.toml`.

   ```sh
   python3 image/build.py --iso --bundle      # build/image/astraOS-VERSION.iso and .tnuup
   ```

   The apps in it are signed with `keys/astraos-apps.key`, or with a key made on the spot when that is missing.

To try it out: `python3 freetnu/tools/vm.py start build/image/astraOS-VERSION.iso --mem 6G`, or any virtual machine with 4 GB of memory.

In QEMU the graphics card of the host can draw (Linux, with virglrenderer; on Arch the packages `qemu-hw-display-virtio-{gpu,gpu-gl,vga,vga-gl}` and `qemu-ui-gtk`: all of them, QEMU crashes when one is missing). Without `virtio-vga-gl` the processor draws everything.

```sh
qemu-system-x86_64 -M q35 -accel kvm -cpu host -smp 4 -m 6G \
  -vga none -device virtio-vga-gl,blob=on,hostmem=1G,venus=on -display gtk,gl=on \
  -device qemu-xhci -device usb-tablet -device usb-kbd -cdrom build/image/astraOS-VERSION.iso
```

`blob=on,hostmem=1G,venus=on` is for Vulkan and needs a host with a Vulkan driver; OpenGL works without it. In astraOS `eglinfo -B` names the card: `virgl (…)`, and not `llvmpipe`.

### For 64-bit ARM

The same steps with `ASTRA_ARCH=aarch64` in front of `tools/universe.py`, `tools/miria.sh`, `tools/build.sh` and `image/build.py`. The results lie beside the others: `build/image-aarch64/astraOS-VERSION-aarch64.iso`. The kernel and the programs of FreeTNU are made with

```sh
rustup target add aarch64-unknown-none && rustup component add rust-src
freetnu/tools/karm.sh
(cd freetnu/userland && cargo build --release --target aarch64-unknown-none)
```

`python3 tools/tryiso.py FILE.iso PICTURES` installs an image of either kind in a virtual machine and starts what it has installed.

A changed version takes updates only from you: put your own address into `assets/source.txt` and your own public key into `assets/release/astraos.pub` (`astra-release key` makes one), and give it a name of its own.

## The rest

- MyAstra for Android: `python3 phone/pick.py`, then `gradle :app:assembleRelease` in `phone/`.
- Astra Code for macOS, Windows and Linux: `cargo build --release -p stage`, then `tools/code.py`.
- The look of Qt programs (`tools/qt`): `.github/workflows/qt.yml`.
