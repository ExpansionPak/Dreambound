# Dreambound

static recompilation of kirby's return to dream land (wii), runs on linux and windows

built on [WiiCompiled](https://github.com/patchzyy/Wiicompiled), the mario kart wii recomp

## you need

- your own copy of the game, US version only (SUKE01)
- wbfs, iso, rvz or ciso

## install

- grab the launcher from releases
- run it, point it at your disc image
- it extracts the game and asks if you want to install the stock mods, say yes if thats what you want
- hit play

## controllers

- wii remotes over bluetooth, or any sdl controller
- up to 4 players
- F10: settings, mods menu
- F5 / F7: save / load state (debug options on)

## mods

- .so / .dll mods, loaded before the game starts
- stock mods come from [Dreambound-mods](https://github.com/ExpansionPak/Dreambound-mods), launcher keeps them updated
- add any repo with a `mods` release to the launcher, same deal
- mod api: `runtime/include/wc_mod_api.h`, dreamkit is built on top of that

stock:
- dreamkit: modding api
- netplay: online with up to 4 friends, p2p lockstep
- rich-presence: advanced discord rpc
- stage-warp: warp to any stage
- kirby-hd: hd textures for kirby's icon and bandana dee's face

## building

linux, clang + cmake + ninja, dotnet 8 for the translator

```sh
python3 tools/kirby/metafortress.py main.dol game-kirby/DATA/sys/main.metafortress.dol
tools/kirby/regen.sh
cmake -G Ninja -B build-kirby runtime -DCMAKE_BUILD_TYPE=Release
ninja -C build-kirby
```

- regen writes `generated/`, takes a while
- launcher: `cargo build --release` in `dreambound-modman`
- windows builds use llvm-mingw, see `packaging/windows/llvm-mingw.cmake`

## license

gpl-3.0, third party schtuff in `THIRD-PARTY-NOTICES.md`
