# Voice transcription

Talk and dictation send 16 kHz mono 16-bit PCM chunks to `POST /api/voice/transcribe?session=<id>[&final=true]`; the
answer is `{ text, final }`, the text of the whole session so far. Where it is transcribed depends on the machine.

## On a Mac

Apple's on-device model, through LoftKit's `loft-transcribe` helper (`setup.sh` builds it). Nothing here changes.

## On Windows and Linux

whisper.cpp, built into the backend through the `whisper-rs` crate (`backend/src/whisper.rs`; the engine is the optional `whisper`
feature, see Building). Audio never leaves the machine.

- **Models** (multilingual ggml, language auto-detected, nothing translated): `large-v3-turbo` (quantized, about 550 MB,
  the recommended one) and `small` (about 190 MB, for weak machines). They are downloaded on demand from the whisper.cpp
  model repository into `.loft/voice/` and loaded once. Nothing is downloaded until the user asks.
- **Download:** `POST /api/voice/model/download { model? }` starts it (and chooses that model), `POST
  /api/voice/model/cancel` stops it (the part stays and the next download resumes from it), `PUT /api/voice/model
  { model }` chooses the model, `DELETE /api/voice/model` removes the chosen one. A model not yet installed is chosen
  once it is, so the one that works keeps transcribing while another downloads. The file's SHA-256 is checked before it is installed; a wrong one is thrown away.
- **Status:** `GET /api/voice/status` has `whisper: { state, model, progress?, reason?, models }`, with `state` one of
  `not_installed`, `downloading` (with `progress` from 0 to 1), `ready`, `failed` (with a `reason`), `unavailable` (this build has no engine). `speech` says the same
  in a line. Without a model, transcribe answers 503 with the reason.
- **Sessions:** a session keeps the text of its finished segments and the audio after them, so a chunk only
  transcribes new audio. The last segment stays open until the next chunk or the final one.
- **CPU:** the baseline. Threads stay at whisper.cpp's default (four at most): on a shared CPU more are much slower.

### Speed

On a 12-core Linux VM (arm64, four threads), `small` transcribed a 64-second clip in 9.7 s in one pass, and each 5-second
chunk of a live session in about 4.3 s. `large-v3-turbo` took 44 s for the clip and about 21 s per chunk, so on a CPU like
that it can't keep up with live talk: use `small`, or a GPU. Every chunk costs about the same whatever its length, because
whisper.cpp encodes a 30-second window each time.

### Building

Voice is the `whisper` Cargo feature, because `whisper-rs` compiles whisper.cpp, which needs:

- CMake and a C++ compiler (`build-essential` on Debian and Ubuntu, `gcc-c++` on Fedora, Visual Studio's C++ build tools
  on Windows);
- libclang for the bindings (`libclang-dev` on Debian and Ubuntu, `clang-devel` on Fedora, LLVM on Windows, with
  `LIBCLANG_PATH` set).

`scripts/voice-feature.sh` checks for them and prints `--features whisper` or nothing. `setup.sh`, `dev.sh` and the
updater use it, so Loft always builds: where the tools are missing it builds without voice and says "Voice is off: it
needs CMake and LLVM. Run ./setup.sh to add them." A later build with the tools turns voice on, with no other change. By
hand: `cargo build --release --features whisper`. A Mac never builds it (the feature adds nothing there).

Without the feature, `GET /api/voice/status` has `whisper: { state: "unavailable", reason, model, models }`, the
download, choose, cancel and remove endpoints answer 503 with the reason, and Talk's transcribe does too. Set up voice and
Settings show the reason instead of a download. CI tests both ways on Linux.

A debug build compiles whisper.cpp optimized (`Cargo.toml`): unoptimized it is far slower than real time.

### Testing

The download, the status and the sessions are tested on every platform with a fake server and a fake engine. With a model,
the clips in `backend/tests/voice/` (English and Portuguese, made with the Mac's `say`) are transcribed in their own
language, in one pass and in chunks:

    LOFT_WHISPER_TEST_MODEL=/path/to/ggml-small-q5_1.bin cargo test --features whisper a_real_model -- --nocapture

### Web

"Set up voice" (`frontend/src/components/VoiceSetup.tsx`) opens from Talk's mic while `whisper.state` isn't `ready`, and
from Settings → Voice on this machine. A Mac's status has no `whisper`, so nothing changes there.
