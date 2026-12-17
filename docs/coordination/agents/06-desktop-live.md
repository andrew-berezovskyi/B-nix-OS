# Q-663 live desktop QA

Build the host runner with the pinned toolchain and exercise two fresh loopback sessions:

    cargo build --locked --release -p xtask
    python3 tools/qa/desktop-live-test.py target/release/xtask --evidence target/bnix/desktop-live-test

The Python standard-library runner checks the real shell viewer and HTTP input, including Launcher search and Files activation, Control Center clicks, and dark/light pixel differences. It checks a Terminal drag at the original and moved window edges, verifies that application text does not alter the locked frame, and confirms that Resuming restores the same frame. It checks status and unchanged rendering for wrong Origin, wrong Host and out-of-range coordinates. The replay also checks Snap left and right, floating restore, workspace focus restoration, and Launcher openings for Calculator, Text Editor, and Task Monitor. Workspace 1 comparisons exclude the shared Dock, which shows newly running apps from workspace 2. With evidence enabled, the two runs preserve 22 original 1280×720 PNGs each and one capture from a separate 1920×1080 Ukrainian-profile host session. Replay compares decoded pixels after the startup of any overlay settles and excludes the live UTC text in the top bar and, only on lock frames, inside the lock panel. The comparison covers the remaining frame and does not modify captured PNG files. The runner bounds startup, requests and reaping and leaves no installed state.

The release host runner completed both sessions under WSL2, with 45 PNG captures, all three rejections, arrangement and app checks, and the pixel replay check passing. This test covers host presentation and event routing. Native Desktop session and guest readiness remain separate work.
