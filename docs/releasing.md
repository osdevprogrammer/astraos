# Making a version known

Computers with astraOS look at `stable.manifest` in the folder `updates` of the site that `assets/files.txt` names (Lookie Sites). It names the newest version, its files and their sums; `stable-aarch64.manifest` does the same for 64-bit ARM. They believe it only if `stable.manifest.sig` was made with the key whose public half is `assets/release/astraos.pub`, so whoever gets into the site cannot give anything to anybody.

1. Set the version in `Cargo.toml` (`27.1.0` is shown as 27.1) and write what is new into `docs/releases/27.1.txt`.
2. Run `python3 tools/licences.py` if a library or a package has changed.
3. Commit, tag and push:

   ```sh
   git tag v27.1 && git push origin tnu-astraos v27.1
   ```

   A tag that is out stays where it is. When something is added to a version after its tag, and before it came out, the next tag has a number at its end: `v27.1-2`. The version stays 27.1, and in step 5 it is `tools/sign.sh 27.1-2`.
4. GitHub builds everything for both kinds of processors, installs it in virtual machines and leaves a draft of the release with the two ISOs, the small one that installs over the network, the two bundles for updates and their sums. Look at the pictures of the run.
5. On the computer that has `keys/astraos-ota.key`:

   ```sh
   tools/sign.sh 27.1
   ```

   It fetches the bundles and checks them, compares the sums of the images with those that GitHub counted, signs the two manifests and publishes the draft.
6. Put the version on the site (below). From then on computers offer the update.

## The site with the files

`assets/files.txt` names the site. A computer fetches from it:

| Folder | What is there | How it gets there |
|---|---|---|
| `updates` | the signed lists, the bundles, `versions.json` | `python3 tools/publish.py COOKIES` |
| `universe` | the packages of universev2 and their signed list | `python3 tools/lookie.py COOKIES freetnu/universev2/out universe` |
| `market` | the lists of the Market and its apps | `python3 tools/market.py build/market --below 27.1`, then `python3 tools/lookie.py COOKIES build/market market` |
| `packs` | what the small image fetches | `python3 tools/lookie.py COOKIES build/image/net packs` |

`COOKIES` is a session of the owner of the site, as `curl -c` writes it. It is as good as the password: it does not belong in the repository. One file may have 1 GB at most.

`tools/publish.py` signs the bundle in `build/image` with `keys/astraos-ota.key` and makes it the newest version. It has to be run for every version: **a release at GitHub alone is not seen by any computer.** For a bundle that GitHub has built, put the files of the run into `build/image` first (those for 64-bit ARM into `build/image-aarch64`). Packages for 64-bit ARM still come from universev2 at GitHub.

When the list of the packages changes, all that is new has to be sent before the list; `tools/lookie.py` does it in that order.

## Two commands for updates

On an installed system `astra-update` updates astraOS (Settings does the same with it), with the settings in `/etc/astra-update.conf` and the key in `/etc/astra-update/keys`. `tnu-update` updates only FreeTNU below it: the kernel, its drivers and programs, from the releases of FreeTNU and with FreeTNU's key. `image/build.py` writes down which files of FreeTNU astraOS has changed or left out (`/usr/share/freetnu/derived`); `tnu-update` does not touch those. An update of astraOS that brings an older FreeTNU than the one that is there leaves the newer one. Both take a snapshot first, and `rollback` goes back to it. Until 27.0.7 there was only `tnu-update`, which updated astraOS.

## The mirror

Computers do not use the mirror while the updates come from the site above (`Mirror=` in `/etc/astra-update.conf` is empty). What follows is for a system whose server is GitHub.

Large files come faster from the mirror in `assets/mirror.txt`, a [Zipline](https://github.com/diced/zipline) server. When a version is published, `.github/workflows/mirror.yml` puts its two bundles and its two images there with `tools/cdn.py`. For that the repository needs the secret `CDN_TOKEN`: the token of the account on that server, which its owner copies there and pastes into *Settings › Secrets and variables › Actions*. Without the secret nothing is sent, and everything comes from GitHub. An older version is sent by hand: *Actions › mirror › Run workflow*.

Nobody has to trust the mirror. What is new is asked at GitHub only. A computer takes the bundle from the mirror if it has one of the length that was signed, goes on from GitHub at the same place if the mirror stops or is slow, compares the sum with the signed one, and fetches everything again from GitHub if it is another. The website sends people to the image on the mirror once it is there, and back to GitHub when it is not.

## Signing on the runner

With the secret `ASTRA_OTA_KEY` in the repository the runner does step 5 by itself. That is more comfortable, and less safe: whoever can push a tag can then update every computer.

**Keep a copy of both keys in a safe place.** Without `astraos-ota.key` no computer can be brought up to date any more.
