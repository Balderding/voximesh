@rem Copy to local-env.cmd (git-ignored) and fix the paths for this machine.
@rem Rust toolchain environment (sets PATH, CARGO_HOME, RUSTUP_HOME, ...):
call C:\path\to\rust\env.cmd
@rem MinGW gcc (the linker for x86_64-pc-windows-gnu):
set PATH=C:\path\to\gcc\mingw64\bin;%PATH%
@rem Optional: build output folder (default: target next to this file):
@rem set CARGO_TARGET_DIR=C:\path\to\target
@rem Optional: folder holding uwr-items\ and uwr-runes-x8\ with .vox files; without it the data tests skip:
@rem set VOXIMESH_TEST_DATA=C:\path\to\vox
@rem Optional: folder with the original 16x16 sprite PNGs (e.g. 004-shortsword.png); without it the sprite tests skip:
@rem set VOXIMESH_SPRITES=C:\path\to\sprites
@rem Optional: folder with the in-game 32x32 item pictures (e.g. 004.png); the sprite gate scores against them (same as --gate-pics):
@rem set VOXIMESH_GATE_PICS=C:\path\to\pictures
