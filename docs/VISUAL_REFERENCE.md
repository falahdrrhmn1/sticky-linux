# macOS Stickies: visual & behavior reference (Phase 1, partial)

Source quality: web search only. No hex values, pixel sizes, or screenshots verified yet. Items marked UNVERIFIED must be checked on a real Mac or from user-supplied screenshots.

## Colors (names confirmed, hex UNVERIFIED)
- Palette names: yellow, blue, green, purple, pink, gray. Source: https://eshop.macsales.com/blog/64252-stickies-app-power-user
- Default new note: yellow background, black text (Monterey/Ventura guide, secondary source).

## Font and size (UNVERIFIED)
- A 2019 Apple Community thread reports the default reset to Helvetica 12 after "Use as Default" on Catalina. User report, not spec: https://discussions.apple.com/thread/250867935
- Default font on current macOS is NOT confirmed. Lucida Grande was a guess and is not supported by search results.
- "Use as Default" saves size and color only, not text color or other styling (MacMost). Source: https://macmost.com/39-tips-and-tricks-to-get-the-most-out-of-macos-stickies.html

## Window behavior (confirmed by Apple guide, paraphrased)
- Title bar drags the note; double-click collapses/expands it (Apple Stickies User Guide: https://support.apple.com/en-vn/guide/stickies).
- Translucent mode: Window > Translucent, shortcut Command-Option-T (Wikipedia: https://en.wikipedia.org/wiki/Stickies_(Apple)). Translucency is a feature the Linux port should consider; it is not in the v1 scope yet.
- Title-bar button layout is an old-style look retained from Mac OS 8 (Wikipedia). Visual match to be checked.

## Implications for the design
- v1 can match colors by name only until hex values are supplied.
- Collapse/expand (double-click title) is a window behavior to add to D11 as optional.
- Translucency is an optional later feature; it needs compositing and must not add GPU requirements.

## Needed from the user (to close this open item)
- Screenshots of Stickies on a Mac: each color, default window size, title bar, and font. Without them, visual fidelity cannot be verified (brief Section 8).
