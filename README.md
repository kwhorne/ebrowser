# ebrowser

A native macOS browser written in Rust, with Arc's sidebar instead of a tab strip. It is a port of
[Cra](https://github.com/VictorKildahl/cra) (MIT, see [NOTICE](NOTICE)) from Swift on Chromium to
Rust on WebKit.

## Licence

ebrowser is MIT licensed, see [LICENSE](LICENSE). It is a port of Cra, whose MIT licence and
copyright notice are kept in [NOTICE](NOTICE), and copied into the app bundle.

## Decisions

- **macOS only.** The UI is native AppKit through the `objc2` crates.
- **Engine: the system's WebKit** (`WKWebView`). There are no Chrome extensions; WKWebExtension is
  the nearest substitute.
- **Goal: Cra's feature set.** Cra is the reference implementation.
- **The data folder stays compatible with Cra's.** `sidebar.json` and the other files are read and
  written in the same format, byte for byte, and Cra's own fixtures are the tests for that.

## Layout

| Crate | What it holds | Cra's counterpart |
|---|---|---|
| `crates/ebrowser-core` | Models and decisions, with no AppKit and no WebKit, with tests | `Packages/CraCore` |
| `crates/ebrowser-app` | The app: window, sidebar, pages, menus | `Sources/Cra` |

The rule is the same as in Cra: code that decides something without a window or a page goes in
`ebrowser-core`, with a test.

## Build and run

    cargo test                       # core tests, including Cra's fixtures
    cargo run -p ebrowser-app        # the browser

Data is stored in `~/Library/Application Support/ebrowser/`.

The build compiles `crates/ebrowser-app/swift/tidy_model.swift` with `xcrun swiftc` (Command Line
Tools are enough) and links FoundationModels weakly, so the app still opens before macOS 26.

## The app bundle

    scripts/bundle.sh                # target/bundle/ebrowser.app, signed
    EBROWSER_NOTARY_PROFILE=<profile> scripts/bundle.sh --notarize
                                     # also notarized, stapled, and zipped for sharing

- A release build for Apple silicon (no Intel), macOS 14 or later, bundle id `no.wirelabs.ebrowser`.
- Signed with the Developer ID in `scripts/bundle.sh` (override with `EBROWSER_SIGN_IDENTITY`;
  `-` signs ad hoc for this Mac only), with the hardened runtime and a timestamp.
- Entitlements (`packaging/ebrowser.entitlements`): camera, microphone and location only, so web
  sites can ask for them behind macOS's prompts. WebKit runs pages in its own processes, so no
  JIT or library-validation exceptions.
- Notarizing needs a notarytool profile in the Keychain, made once with
  `xcrun notarytool store-credentials <profile> --apple-id <apple id> --team-id <team>`.
- The icon is drawn by `packaging/make-icon.swift`:
  `swift packaging/make-icon.swift /tmp/AppIcon.iconset && iconutil -c icns /tmp/AppIcon.iconset -o packaging/AppIcon.icns`.
- A signed build is a new app to the Keychain: macOS asks once before it reads the
  "ebrowser Safe Storage" item an unsigned `cargo run` build made.

## Status

- [x] `sidebar.json`: spaces, containers, tabs, folders, splits, live folders and themes, loaded and
      saved as Cra does (all 9 sidebar fixtures), and repaired on load as Cra does: missing
      containers made, a list shared by every space in older files split per space, children that
      don't resolve, splits down to one pane and containers of spaces that are gone cleared, and
      anything no container reaches (a cycle too) put in Today rather than lost
- [x] `settings.json`: all 165 of Cra's settings, with its migrations and its strict and lenient keys
      (all 5 settings fixtures), Air Traffic Control routes, Developer Mode hosts, filter list catalog
- [x] Address versus search (`TypedURL`) and search engines
- [x] Minimal app: sidebar with Today tabs, address field, one WKWebView per tab, ⌘W/⌘R/⌘[/⌘];
      reads settings.json for the search engine and where new tabs go
- [x] What pages ask of the person (Cra's WebKitBrowser): `alert()`, `confirm()` and `prompt()` as
      sheets on the page's window ("example.com says"); a file input's open panel (several files
      and folders when the input takes them); the camera and microphone behind Arc's question
      ("Allow meet.google.com to access your camera, microphone?", Allow and Not Now, Allow kept
      for the site until the app quits, after macOS's own prompt for the app)
- [x] Downloads: a response marked as an attachment, a link with `download`, or a type WebKit can't
      show is saved into ~/Downloads under its own name, made safe and numbered as Chromium does
      ("report (1).pdf"); Arc's toast counts it up and, when it's done, shows the file in Finder
      on a click; the file is quarantined as a web download and marked with where it came from
      (Finder's "Where from": the file's address, then the page's)
- [x] `windows.json` (windows, frames, selected tab per space, sidebar width, Little Window site
      profiles, legacy single-window files) and `archive.json`, `history.json`, `commandbar.json`
      (all their fixtures)
- [x] Archive: ⌘W archives a Today tab, ⇧⌘T puts it back at its place (or into its folder), and
      so does ⌘Z in the browser window as in Arc (Cra's undoClosedTab), unless the keys are in a
      text field or a page's editable element, whose own undo it is, or a tidy is there to undo.
      After Delete Folder or a Tidy group's Close Group (Cra's ReopenClosedGroup, #1207), ⌘Z
      builds it again in its place with its tabs, folders open or closed as they were; ⇧⌘T after
      Delete Folder brings the folder first and then a tab a press (Arc 1.176.1), and a Tidy group
      whole. Kept in memory only: after a relaunch the tabs come back one at a time. A favorite's
      Remove Favorite (Cra #806) sends it to the Archive, or deletes a shared one, and ⌘Z puts it
      back in its place while nothing was closed since; a space's own split favorite has Remove
      from Favorites, which puts it in Pinned;
      auto-archive of idle Today tabs per profile at launch and when the app becomes active
- [x] App remembers its window frame, focused space and selected tab across launches
- [x] Settings ▸ Shortcuts and `keybindings.json` (Cra's KeyBindingRegistry, ShortcutsPane,
      KeyChord, ShortcutSearch): every menu bar command with its key, searched by name or by a key
      typed out ("command e", "⇧⌘T"), changed ones first; click a key and press the new one (⌫
      none, Esc stops; a bare letter isn't taken), a key another command holds is named in red,
      Reset gives back the menu's own. keybindings.json holds only the changes, in Cra's format
      (its per-chord priority is read past), and the menus take them at once
- [x] Shortcuts' priorities (Arc 1.172, Cra's ShortcutPriority and UseBothPresses): Prefer ebrowser,
      Use Both ("Press ⌘R again to Reload Page") or Prefer Websites per command, kept on its chords
      in keybindings.json as Cra writes it; a page script says whether the page kept a press
- [x] More keys per command (+ in Settings ▸ Shortcuts; Cra's ⇧⌘] and ⇧⌘[ for Next and Previous
      Tab, ⇧⌘= for Zoom In) and Cra's ids, so Cra's or Arc's keybindings.json fits
- [x] Cra's keyed commands: Next and Previous Tab (⌥⌘↓ ⌥⌘↑), Next and Previous Recent Tab (⌃⇥ ⌃⇧⇥),
      ⌘1–⌘8 and ⌘9 for the last tab (favorites, then the rows in sight, a split once), Zoom In,
      Zoom Out and Actual Size with Chrome's steps and Arc's toast, Stop Loading (⌘.), Force
      Reload (⇧⌘R), Copy URL as Markdown (⌥⇧⌘C)
- [x] Find in page (Edit ▸ Find… ⌘F, Find Next ⌘G, Find Previous ⇧⌘G, Use Selection for Find ⌘E) after Cra's FindCommand and FindBarView: a 300 × 38 pt card in the top trailing corner of the tab, Peek or Little Window page with the keys, the count ("2/14"), ▲ ▼ ✕, Return and ⇧Return, Esc; ⌘F opens searching the page's selection; the search runs again once the page has loaded another document (FindAfterLoad), and the bar goes with its tab. WebKit's own find gives no count, so a script in ebrowser's content world searches the text the page shows, across elements and without case, and marks every match as Chrome does (yellow, the current one orange)
- [x] Arc's tab switcher (⌃⇥, ⌃⇧⇥) after Cra's TabSwitcher: while ⌃ is held, a panel of the space's open tabs shown most recently (at most five, the one on screen first, a split as one card with its panes) comes up over the window after 0.15 s, each card the page's last look over its favicon and title, the picked one on the space's colour; Tab, ⇧Tab, ` and the arrows move, Return or letting go of ⌃ switches, Esc or a click outside cancels, a click or the pointer picks a card. A quick tap or the menu switches without the panel
- [x] Tab switcher: tabs shown before a relaunch follow by the time each was last shown (kept in sidebar.json, Cra's RecentTabOrder); Next and Previous Recent Tab in All Spaces (⌃⌥⇥ ⌃⌥⇧⇥, Cra's #467) over every space's tabs, a pick from another space switching to it; the find bar's ▲ ▼ ✕ with Arc's faint rounded square under the pointer (Cra's FindBarButton)
- [x] Find in frames: each frame below the top one reports itself to ebrowser's world, a search counts in every frame and numbers the matches one after another (the top frame first), the current one marked in its frame and that frame scrolled into the page's view (a frame on another site too). WebKit paints no mark on text that sits straight in `<body>`
- [x] The tab shown after a close, as Cra's CloseSuccessor (#105, #1443; Arc 1.177, Dia 1.60): a
      Today tab hands over to the first tab a link in it opened, else to the tab whose link opened
      it (each only as a Today row in sight with its page), then back through the tabs the window
      showed before, newest first, to the first with its page in the same space, then to its
      neighbour among the Today rows in sight, the one above first; a pinned tab or favorite only
      walks back, else shows nothing. A tab a link opens keeps its opener (Arc's referrerID), and a
      ⌘-clicked link opens behind the page, unread (⇧⌘ in front). ⌘W on a silent favorite only
      deselects it, its page running on (Cra #740), one away from its pinned page going back there
      in the background (#804); one playing sound, or closed from its own menu, unloads (#803);
      repeated ⌘W walks back F3 → F2 → F1 (#870)
- [x] Where a link's tab goes (Cra's LinkTabPlacement, #1106, #532): a page's own new tab in front
      of it goes right below its source in Today, after the tabs that source opened before and
      the ones those opened (Arc's A, 1, 1a, 2); a split's below the split; a pinned tab's or
      favorite's after its latest list in Today; a live folder's where new tabs go. One behind the
      page goes there only with Settings ▸ Links ▸ "Open background tabs below the current tab",
      else into its Tidy Tabs group or where new tabs go
- [x] Sidebar width: kept per window in windows.json, and its edge dragged as Arc's within
      164–500 pt, pulling to 228 pt (four tiles' width) when moved slowly near it; under 82 pt the
      sidebar hides, and a double click on the edge gives 228 pt
- [x] Arc's own toolbar preference for the toolbar migration: settings from before the mark take View ▸ Show Toolbar from Arc's `topBarURLEnabled`, read once from its preferences file (Cra's migrateToolbarDefault, ArcImporter.showsToolbar)
- [x] Spaces in the sidebar: dock at the bottom, ⌃1–⌃9 and ⌘⌥←/→, New/Rename/Delete Space, each
      space remembers its tab; Cra's ten theme presets and Auto, drawn with Cra's palette and Oklab
      gradient over the whole window. A space's icon heads its name and marks it in the dock: its
      picture (a PNG of at most 384 px, as Cra stores it) in full colour, else its SF Symbol in the
      text's colour, else its emoji, else a dot in the dock. Arc's planet, pizza and skull, which
      have no SF Symbol, are drawn from Ionicons as Arc draws them (the bundle carries the font;
      a build run from target/ shows the SF Symbol stand-in). Change Space Icon… (a space's menu in
      the header or the dock, or the Spaces menu) opens Arc's picker in a popover: Emoji | Icon |
      Image and Remove Icon; a search over the emoji's names, or over every SF Symbol the Mac draws
      by name and keyword (read from macOS' own metadata, nothing of Apple's copied), and a menu
      beside the search field to browse Suggested, All Symbols or one of the SF Symbols app's
      categories (the tab opens on All for a symbol past the suggestions); Return picks a
      symbol search's first match, Esc clears a search and then closes; the Image tab takes a
      picture from Choose Image… or dropped on its tile, scaled once to a 96 px PNG. A tab's or a
      favorite's Change Icon… opens the same picker: the pick is drawn into a picture kept in the
      favicon cache under a key of its own (custom-emoji-/-symbol-/-), and Use Site Icon goes back.
      A folder's Change Icon… is Arc's folder picker: an Icon title, Remove while it has one, Arc's
      24 glyphs first, then the space symbols, with the search and the category menu; folder rows
      draw Arc's folder glyph (Cra's FolderGlyphView, Core Animation layers) with the icon on its
      front: opening turns its panels in perspective about their hinge, closing turns them back.
      Settings ▸ Tabs ▸ More folder icons (Cra's own, off as in Arc): a folder's picker is then
      Emoji | Icon with Inside Folder | Replace Folder under it, the icon on the folder's front or
      alone in its place (`folderEmoji`, `folderIconReplaces`); off, an emoji isn't drawn
- [x] Favorites (tiles), Pinned (⌘D, folded by clicking the space's name), folders (open/close,
      New Folder, rename, delete), right-click menus on rows and spaces. A closed folder keeps the
      open tab in sight (Cra's FolderPeek, Arc's `peekedFolders` in windows.json): picked inside
      closed folders, the tab is listed one level under the outermost and the folder's glyph gets
      Arc's three dots; opening the folder shows all of it, closing it keeps only the open tab, and
      closing the tab takes it out; the open tab let go on a closed folder stays in sight under it
      (Cra's dropIntoFolder). With Settings ▸ Tabs ▸ "Show loaded tabs in closed folders" on
      (Cra's own, off as in Arc), every tab with a loaded page stays in sight under its closed
      folder too. Closing the tab on screen hands over to the row in sight below
      it, else above, never to a tab hidden in a closed folder (Cra #105). A tab's menu has
      Cra's "Move to Folder ▸": the space's Pinned folders, the tab's own ticked, and "New
      Folder" with the tab in it; the open tab moved into a closed folder stays in sight under it
- [x] Tidy Tabs (Arc Max, Cra's TidyTabs): Today's divider shows Tidy when Today holds six tabs or
      more with a loose one Tidy hasn't seen, and Apple Intelligence's model is ready. The loose
      tabs' titles go to the Mac's own model (FoundationModels, through `swift/tidy_model.swift`;
      nothing leaves the Mac) with Arc's request, one group name per tab; the answer becomes named
      groups under Today, Arc's semibold headers, with Cra's rules (names joining Today's groups,
      at most 60 tabs, a model naming each tab leaves them loose, Cra #594). A group's menu has
      Rename Group and Close Group (its tabs to the Archive); a group left empty goes. ⌘Z right
      after takes the tidy back (Cra's undoTidy), unless the keys are in a text field or a page's
      editable element, whose own undo it is; a tab closed or reopened since comes first. The
      switch and the model's state are in Settings ▸ General. While it works, Cra's own broom
      (`broom.rs`) sweeps beside "Tidying…" and the divider becomes a sine wave travelling left
      (Arc's SquiggleDivider), keeping their beat when the sidebar is rebuilt; once it is over the
      wave flattens over 0.4 s while the broom settles upright and the button fades, and the plain
      line comes back. The pointer on Tidy lights its label and broom, also when the sidebar is
      rebuilt under it (Cra #1546)
- [x] Tab sleeping (Cra's TabSleepPolicy, #136 and #153): Settings ▸ Tabs ▸ Memory's "Free memory
      from unused tabs" closes the page of a tab out of sight past its time (Arc's 4 hours by
      default; 15 minutes to 8 hours), keeping the 10 tabs used last at 4 hours or more, and any
      page loading, recording or playing media; a pass a minute asks at most 16. A page holding
      text you typed (trusted input only, still there on the address it was typed on, noted in
      ebrowser's own script world) or with its own onbeforeunload stays awake, as in Cra, and is
      asked again after 10 minutes. Settings ▸ Tabs ▸ "Always keep these sites active" (Cra's
      KeepActiveSites, Arc's list at arc://settings/performance): a sheet of sites, each with its
      subdomains or that address only, added by typing or from the sites open now; their pages
      never sleep by the clock and go last under memory pressure (saved as Cra's keepActiveSites) "Free memory when
      the Mac runs short" (off by default) reads macOS's pressure level each pass, as Cra does
      (kern.memorystatus_vm_pressure_level), and while it is short closes the pages hidden longest,
      none left in the last 5 minutes: 3 every other minute at warning, 9 a minute at critical. "Unload Tab" in a
      tab's right-click menu (Cra's own) closes its page now, the open tab handing over to the one
      shown before. The tab stays, and opened again its page comes back with its back and forward
      list (WKWebView's interactionState, in memory until quit). Settings ▸ Tabs ▸ "Fade pinned
      tabs that aren't loaded" and "Fade Today tabs that aren't loaded" (Cra's UnloadedTabFade, its
      own, off as in Arc) draw the icon and title of a row at half opacity while its tab has no page
      and isn't open, each switch for its own section
- [x] Favicons: the page's own icon per tab, site icons fetched for rows not loaded (no cookies;
      no local addresses from public pages, checked on the one lookup the connection uses, so
      DNS rebinding can't get past it; never the Fetch standard's bad ports, on any hop; no
      proxy), Cra's keys and `Favicons/` PNG cache,
      one-gray glyphs (GitHub) drawn in the sidebar's ink; in rows, tiles and the command bar
- [x] The open favorite's tile in its icon's colour (Arc 1.175, Cra's FavoriteSelectionTint): the
      icon's main hue rims the tile at 2 pt and lightens its fill; an icon with no colour of its
      own gets Arc's neutral rim
- [x] Drag and drop in the sidebar with Cra's rules: rows and tiles reorder (quarters and halves
      of a row), a folder's middle takes a row, the gap between Pinned and Today splits them,
      Favorites take tabs by the tile's half, a space in the dock takes a row to the top of its
      Today; insertion line, folder fill, floating row, autoscroll, paging spaces at the sidebar's
      edge, Esc to cancel
- [x] Sidebar resizing as Arc: 164–500 pt, a slow drag snaps to 228, double click gives 228;
      saved to windows.json
- [x] Drag in from other apps and pages (Cra's `SidebarLinkDrop`, #419, #926): a link let go over
      the sidebar opens as a new tab where the line shows (before or after a row, a folder's
      middle at its top), in the background with the page in front staying; titled by the link's
      text; a file the browser shows (PDF, image, page, media) from the Finder opens too;
      selected text searches with the space's engine, or opens as an address typed without its
      scheme; never `file:`, `javascript:` or a link that isn't a web page's, never into a split
      or a live folder. As in Cra, a row offers nothing to other apps
- [x] ⌥-drag copies a tab (Cra's `SidebarOptionDrop`, #1067): the copy cursor while ⌥ is held, the
      tab stays, a copy of its page goes where it is let go (a slot or a folder) and is the one
      open; into a split it moves as before
- [x] Picked tabs (Cra's pick, PickedTabsMenu, PicksAfterDrop; Arc 1.17x): ⌘-click picks a tab
      and ⇧-click the run of tabs to it, the open tab with them, drawn as the open tab is; a
      plain click or another space ends them. A picked row drags every pick with it, in their
      order (into a split only the one dragged, and the picks end), and its menu acts on all:
      Copy Links (one per line), Open in Split View (up to the pane limit), Move to ▸ a space,
      New Folder with N Items, Archive Tabs (a pinned pick too)
- [x] With folders on cards the list opens a row's gap where a dragged row would land, in place
      of the line, and closes it as the pointer moves on (Cra's SidebarDragGap, Dia 1.60)
- [x] The picked tabs' menu in Arc's order (Cra's PickedTabsMenu): Copy Links, Share N Items… (macOS's
      share menu with their links; Cra's own folder link needs Cra's site), Change Icon… (greyed as
      in Arc), Mute/Unmute (WebKit's page mute, kept on the tab), Open in Split View, Duplicate,
      Move to ▸, New Folder, Archive Tabs, Archive Tabs Below (greyed as in Arc); a muted tab's row
      shows a speaker before its title, and a click on it unmutes the tab
- [ ] Drag: a row let go outside every window opening in a new window (Cra's tear-off: it needs
      more than one main window, which ebrowser doesn't have yet). Mute is offered whether or not
      a pick plays sound
- [x] Hide Sidebar (⌘S, or its edge dragged under 82 pt) as Cra: the page fills the window, the
      window's buttons go, saved per window in windows.json and taken by new windows; Arc's
      floating sidebar slides out over the page when the pointer rests 0.1 s at the left edge (or
      beside the window), stays while the pointer is on it or 76 pt past it, a held button or
      typing in its address field, and goes back after; a window with no tab holds it out
- [x] Floating sidebar: comes out on a spring that overshoots a little and settles, over glass
      (the page behind blurred under the space's colour)
- [x] Floating sidebar: its own resize handle on its edge (it stays out while dragged and stops at
      the narrowest instead of hiding); Reveal Tab in Sidebar (⌃Space, Cra's revealSelectedTab):
      the open tab's folders opened and its row scrolled into sight, a hidden sidebar out for 3 s
      while the pointer stays off it, a second press sending it back
- [x] Settings ▸ Toolbar ▸ Sidebar on the right (Cra's SidebarSide, GitHub #464): the window in a
      mirror, the window's buttons in the sidebar's top row, the hidden sidebar's edge, its
      floating slide and the resize drag on the right
- [x] Cra's ⌃Space key ring (Cra's SidebarKeyRing): with the toolbar hidden, ⌃Space draws a ring
      round the open tab's row and the sidebar takes the keys; ↑ ↓ move it over the favorites, New
      Tab and the rows in sight, Return opens the row (or a new tab), Esc or ⌃Space again ends it
      and gives the keys back, typing opens the command bar with the text, a click ends it
- [ ] Floating sidebar over a page in full screen (⌘S over a video): WebKit shows an element in
      full screen in a window of its own, which the sidebar cannot go over
- [ ] Theme editor, hover fills, grain texture, Peek of closed folders
- [x] Command bar (⌘T new tab, ⌘L current tab, "New Tab" row): Cra's scoring, ranking, dedupe,
      inline and typed-site completion, learned picks; open tabs, archive, history, popular sites,
      commands, "Focus on <space>", "Move Tab to <space>"; history.json and commandbar.json kept
- [x] Command bar: the search engine's suggestions (Cra's SearchSuggestions): searches and sites
      before the first loose match, asked for the newest text on one thread, with no cookies and
      no proxy, the last answer held while the next loads; Arc's (i) notice ("We talk to your
      search engine…", Search Settings…, Dismiss for good) and General ▸ "Include search engine
      suggestions". Arc's site search: the start of a site's host (`you`, `github`, `wiki`) offers
      "Search YouTube  Tab", Tab puts the site's pill before the field and Return searches there;
      `%` Tab searches the space's open tabs (Cra #49); Backspace on the empty field leaves the
      scope with its text, Esc returns the bar to how it opened
- [x] Command bar keywords (Cra's `SiteSearch` over Chromium's `keywords`): a search engine's keyword
      typed out in full (`yt`) offers "Search YouTube  Tab" ahead of Arc's sites, one only started
      from two letters on and after them; the pill keeps the colour of Arc's site it searches;
      Chromium's templates filled as Cra does (`{google:baseURL}`, empty fields dropped); Space after
      a keyword typed (not pasted) works as Tab where "Space or Tab" is chosen (Cra #944, Arc's
      default is Tab alone); Settings ▸ Search lists the engines Tab takes, with Add… (name,
      keyword, address with `%s`) and Remove, kept in search_engines.json; Import from Arc brings
      Arc's engines and its Space or Tab choice from each profile's Web Data and Preferences, not
      the starter pack nor anything but web addresses
- [x] Command bar actions scope (Arc's `typeTravel`, Cra's `ActionSearchScope` #195): Tab on the
      empty field puts an "Actions" pill before it; every command with its key, the most used
      first, New Tab and Edit URL left out; typed, the ones the text names, use nudging them;
      Backspace and Esc leave it as they leave a site
- [x] Command bar: Tab into a scope dips the bar and washes the site's colour through it,
      fading over 1.2 s; Backspace out dips it (Arc's arc_commandBarBounce and SplashView)
- [x] Command bar: ⌘T's folder rows ("Show in Sidebar": a folder named as typed first, else one
      whose word starts so; it opens, with the folders around it, and its row comes into sight),
      Arc's "Pin to <space> / <folder>" for the tab shown, and NFC for typed text and every key, so
      "é" typed either way matches (Cra's searchableFolders, FolderMoveTarget, CommandBarScore)
- [ ] Command bar: Ask ChatGPT (sends the text to chatgpt.com; not ported)
- [x] Library in the sidebar (⇧⌘L, ⌘Y for History, Esc): Archived Tabs grouped by day with search,
      Cra's filter (how the tab closed, where it was), restore with Cra's "Tab restored…" toast,
      Open in New Tab, Copy Link, Remove, Clear Archive…; History grouped by day (ebrowser's own
      history.json; Cra shows Chromium's history page), Delete from History, Clear History…
- [x] Cra's "Auto archived N tabs" toast, once you are back at the app (opens the archive)
- [x] Library ▸ Downloads (⌥⌘L, Cra's DownloadList, DownloadRow and DownloadMenu): finished files
      kept in Cra's downloads.json (the newest 200; one row per file, gone once the file is) and
      this session's running, failed and cancelled downloads, newest first under day headings,
      searchable; a row shows the file's icon, its name and Arc's line ("PDF", "Movie from
      pixabay.com", or how far a running one has got), opens the file on a click, and has Arc's
      menu: Open, Copy (the file), Show in Finder, Cancel Download, Hide from ebrowser and Move to
      Trash; the page's menu opens the Downloads folder. Not yet: Cra's ring and time left on a
      running row, pausing (WebKit can't), the tray over the Library button, Tidy Downloads
- [x] Library: Arc's Filter panel in the search row's place on Archived Tabs (how and where a tab
      was closed) and Downloads (the profile each download came in, now recorded), chips that
      widen within a question and narrow across, Done or Esc for the search again; Clear Archive…
      and Open Downloads Folder on the page buttons' right-click (Cra's LibraryFilterPanel,
      pageMenu); the "Auto archived N tabs" toast waiting until someone is at ebrowser: active
      with input in the last minute, just come to the front, or the first key, click, scroll or
      move in it (Cra's AutoArchiveNotice)
- [x] Two fingers sideways over the sidebar (Settings ▸ "Swipe between spaces"): the list follows
      them and settles on the next or previous space (past halfway, or a flick over 0.8 widths a
      second), past the first space into the Library, past the last on Arc's rubber band where a
      ring fills and, held full 0.1 s, a lift asks for a new space; a tick as a space settles or
      the ring fills (Settings' haptic feedback); a gesture goes one way, decided on its first move
- [ ] Library: Media, Easels, Spaces and Boosts pages; the swipe showing the next space's list
      beside the current one, and the Library following the fingers in (it opens when let go); the
      toast's waiting count kept over a quit
- [x] Split View after Cra: panes side by side or stacked, 10 pt apart, 220 pt minimum
      (`SplitPaneLayout`, Cra's tests measured on Arc), the focused pane ringed, dividers dragged
      with an even snap, 4 panes (8 with "More panes"); a tab resting 0.2 s on a tab's middle
      splits with it, a split row's middle takes a tab; View ▸ Add Split View ⌃⇧= (command bar:
      a page in a new pane, an open tab joins), Close this Split Pane ⌃⇧-, Separate Page, Expand
      Current Split, Flip Orientation, Next/Previous, ⌃⇧1–4; split rows as pane cells with
      Separate All Tabs, Add Tab…, Convert to Vertical/Horizontal and per-pane Separate; a pinned
      tab stays and a copy of its page joins; a split left with one pane gives way to it
- [x] Split View's shapes after Cra: with Links ▸ "Show four panes as a grid" four or more panes
      sit two by two, and with "Stack panes in a split" panes stack in lines, each with its own
      dividers (`GridLayout`, `StackLayout`); a split row's menu has Layout (Side by Side, One
      Left / Three Stacked, Grid, Stacked, One on Top… with the one showing checked, the pane
      whose menu it is the big one) and Swap Panes / Swap With ▸; a tab dragged from the sidebar
      onto the page opens where it is let go, or takes a pane's place, or stacks on a pane's top
      or bottom, over an empty region with Cra's "Add Bottom Split" pill; a pane dragged by its
      bar or address trades places with the pane under the pointer (the bar no longer moves the
      window in a split; alone it moves it, and a double click zooms as macOS is set to);
      ⌥-click opens a link in a new pane, and a middle click in a split adds one with Links ▸
      "Middle-click a link in a split to add a pane"; Links ▸ Split View has Cra's four switches
      (`SplitStacks`, `SplitGridLayout`, `SplitLayoutPreset`, `SplitPaneSwap`,
      `SplitDropProposal`, `LinkSplitClick`)
- [x] Split View: the pane bar's own menu (a button beside Close in a split: Layout, Separate Tab
      from Split, Swap With, Flip Split View Orientation, Copy Link, Close this Split Pane)
- [x] Split View: a tab or a link dragged over the page opens the new pane's place, the panes
      sliding aside for it (Cra's drop region); a link dragged from a page within 60 pt of a
      pane's edge opens there as a pane, elsewhere the page keeps the drag
- [ ] Split View: full-screen video in a pane checked in the app
- [x] Peek after Cra: a pinned tab's link to another host, a Shift-click, or a pinned tab's pop-up
      opens on a card over the page (80 % wide, 12 pt from top and bottom, Cra's PeekLayout
      measured on Arc), growing from the click with Arc's timings while the page behind fades to
      28 %; Close, Expand (⌘O, a tab at the top of Today with the page as it is) and Add To Split
      beside it; Esc, ⌘W or a click beside the card close it; a new-tab link inside it leaves for
      a tab
- [x] Little Windows (Arc's Little Arc): ⌥⌘N's card in the screen's top-right corner grows from
      that corner to the page (1400 × 900, or the size kept in windows.json); the bar shows the
      host (a warning for plain http) and "Open in <space>" (⌘O, or a space from its menu) moves
      the page to the top of that space's Today; closed, the page goes to the Archive marked as
      from a Little Window; ⌥⌘-clicked links open in one with the setting on; ⌘L, ⌘R, ⌘[ ⌘] and
      ⌘W act on it while it has the keys
- [x] Peek: the page behind scaled to 98.5 %, the card growing from the pressed link's own
      rectangle (a page script reports it), a Peek per tab that waits hidden while another tab
      shows and goes with its tab (Cra's PeekPresence), Arc's two-finger swipe over the page
      around the card that shrinks it and closes past 60 pt or settles back in 0.19 s (Cra's
      PeekSwipe), and Arc's close rule (Cra's PeekCloseHold): while the page uses the camera or
      microphone, Close, ⌘W, Esc, a click around it or a swipe turns Close into Arc's red
      "Confirm" pill for 10 s; then Close, ⌘W or Esc closes, and a click around it or a swipe
      keeps the pill
- [x] Peek: Esc goes to the Peek's page first (Cra's PeekEscapePresses, #520): a page that leaves
      it (WebKit hands it back) closes the Peek; one that keeps it (Gmail) turns Close into Arc's
      red "Confirm" pill for 1 s, and Esc again then closes the Peek before the page sees it
- [x] Little Windows: their own command bar, 500 pt wide in the window, from a click on the
      address, ⌘L or ⌘T, the address selected and the rows under it; a page picked loads in the
      Little Window, a tab or the Archive's page in the browser window, which comes forward (Cra's
      CommandBarOpening, LittleWindowController.handleCommit); the profile chip before the address
- [x] Little Windows: archived after hours without the keys (Settings ▸ Links ▸ "Archive Little
      Windows after": 1, 6 (default), 12 or 24 hours, or never; Cra's LittleWindowArchive), the
      page into the Archive as a closed one; ⌥⌘N from any app (Settings ▸ Links, on by default) as
      a macOS hot key. Arc registers the same ⌥⌘N for Little Arc, so with Arc running both may
      answer
- [x] Settings (⌘,): General (search engine, default browser), Tabs (archiving, folders, fading,
      memory), Links (Peek, Little Windows), Passwords
      (the saved logins, to remove) and Import
- [x] Import from Arc, after Cra's ArcImporter: Arc's spaces with their icons and themes, favorites,
      pinned tabs and folders (Arc's bookmarks), Today, split views and archived tabs, as new
      spaces ("Home 2" when "Home" is taken); Cra's Arc fixture is in fixtures/cra/arc. Arc's
      files and both Keychain secrets are read on a thread of their own (the Import pane looks at
      Arc in the background too), so the window goes on while macOS asks; only the merge into the
      sidebar runs on the main thread
- [x] Import from other browsers (Settings ▸ Import ▸ "Import from", after Cra's BrowserSources,
      ChromiumImporter, FirefoxImporter, SafariImporter and PasswordCSV): Chrome, Brave, Edge,
      Opera, Opera GX, Vivaldi, Chromium and Helium give each profile a space (its bookmarks bar
      pinned, the rest in "Other Bookmarks", its last session's tabs in Today) on a profile of its
      name, and their passwords, cookies, history and search engines; Firefox gives its default
      profile's bookmarks, last session (mozLz4) and history; Safari what it exports itself (the
      .zip of File ▸ Export Browsing Data to File…: bookmarks without the Reading List, passwords
      and history); a bookmarks .html file from any browser a space; and "Passwords from a .csv
      File…" any browser's or password manager's export. Only browsers whose folder is there are
      listed, and nothing inside one is read before it is chosen
- [x] Work off the main thread (crates/ebrowser-app/src/work.rs): icons are fetched and made
      PNGs on a pool of six worker threads, not a thread per page load, and written to disk one
      at a time in order. Every data file is copied on the main thread and turned into JSON and
      written on that disk thread; at quit the app waits for it, and a write cut short by a crash
      leaves a temporary file that the next launch removes
- [x] Large amounts (tests/scale.rs; `cargo test --release -p ebrowser-core --test scale --
      --ignored --nocapture` prints the timings): items are found by id through an index that
      checks itself against the list; a removed item takes the last one's place (Cra keeps items
      in a dictionary, so their order in sidebar.json means nothing); the Archive is a deque; the
      command bar's search keys are made once when it opens; Library groups days with a map; the
      sidebar lays out every row as data but makes views only for the rows in or near view
- [x] Passwords from Arc: every profile's Login Data, decrypted with the "Arc Safe Storage"
      Keychain secret (macOS asks first), kept in logins.json (owner-only from the first byte)
      with each password as `v20`: AES-256-GCM under a key from ebrowser's own "ebrowser Safe
      Storage" secret, a random nonce each and the site and user bound in (older `v10` entries
      move over on first use; the key is read off the main thread, and what needs it waits). When
      the user focuses a visible sign-in field of the page's own origin, over https or on
      localhost, by a press on it or its label or Tab from a field of the same form (a page's own
      `focus()` counts as trusted in WebKit, a press can't be made by a page), a sheet asks "Fill in … for …?" and fills only on Fill,
      through a script in WebKit's client world that pages can't reach. Debug builds take
      `EBROWSER_TEST_ARC_SECRET` and `EBROWSER_TEST_SECRET` instead of the Keychain, so tests
      never read it; fixtures/make-arc-logins.py writes the made-up Login Data
- [x] Saving passwords: after a sign-in by the user's own hand (a form sent by a press in it or
      Enter in it, a sending button clicked or Enter with a password typed; not Show, Cancel or
      Forgot, and not a page's own `requestSubmit()`); the sign-in page is kept without its query
      or fragment, once the page loads another or its password field goes, a card over the page offers
      Save, Never (kept as neverSave in logins.json, listed in Settings to undo) or Not Now, or
      Update when the user is saved with another password; nothing when it is saved already. A
      form with three password fields saves the new one. The password waits in memory only, for
      at most 60 seconds, and goes with its page when that closes
- [x] Show and Copy in Settings ▸ Passwords, behind the Mac's owner check (Touch ID, an Apple
      Watch or the login password, as macOS offers), which then holds for 60 seconds as in
      Chromium's password manager, which Cra uses. One password shows at a time, selectable, and
      hides after 60 seconds or when Settings closes, when the next Show or Copy asks again. A
      copy is marked concealed for clipboard managers (org.nspasteboard.ConcealedType) and leaves
      the clipboard after 90 seconds, or at quit, unless something else was copied since. Debug
      builds take `EBROWSER_TEST_OWNER=allow|deny` and `EBROWSER_TEST_PASTEBOARD=<name>`, so tests
      neither wait on Touch ID nor touch the real clipboard
- [x] Cookies from Arc (Settings ▸ Import ▸ Cookies), to stay signed in: every profile's Cookies
      database read from a copy, as Cra reads it: not expired, not partitioned under another site,
      values decrypted with the same "Arc Safe Storage" key as the passwords (one Keychain prompt
      for both), and from database version 24 checked against the SHA-256 of their host, which
      proves the key. Where profiles share a cookie, the most recently used wins. They go into
      WebKit's own cookie store, which every page uses: host-only ones stay host-only, domain ones
      keep their dot, Secure, HttpOnly, SameSite and expiry come along (WebKit caps expiry at 400
      days, as Chromium does); session cookies last until quit. Values are wiped from our memory
      after, and never logged. `fixtures/make-arc-cookies.py` writes the made-up database
- [x] Full screen (Cra's WindowFullscreenLayout, CardFill, FullScreenWindowClose): View ▸ Enter Full
      Screen (macOS gives it Globe-F); with the sidebar hidden the page fills the screen, square, and
      the sidebar waits past its shadow; shown, the page keeps its inset and corners. A window quit
      in full screen opens in it again, with the frame from before kept in windows.json. File ▸
      Close Window (⇧⌘W) in full screen leaves it first, so macOS 27 keeps no empty Space. A page's
      own full screen (video, slides) is WebKit's window; its corners go square there and the panes
      lay out again when it is back. Esc is Arc's (WindowFullscreenEscape): "To exit full screen,
      press ⎋." on the way in (not when restored at launch), then a press nothing else used shows
      "⎋ again to exit fullscreen" and one more within 4.85 s leaves; a press the page uses (a
      dialog, an editor) never counts. Not ported: Exit has no other keys than ⎋
- [x] Sidebar title row (Cra's SidebarHeaderLayout, toolbar hidden): the toggle after the window's
      buttons and ← → ↻ at the right end; below 212 pt ← → and ••• (Reload, Toggle Sidebar). In
      full screen the toggle takes the window buttons' place, 13 pt in. Not ported: Developer
      Mode's row, and Arc's own drawn ••• popover (an NSMenu here)
- [x] Toolbar above the page (Cra's ToolbarComposition and ToolbarAddressPlacement, View ▸ Show
      Toolbar ⇧⌘D, `showToolbar`): one 32 pt bar per pane with ← → ↻ (✕ while loading), the host
      centred on the bar (a click opens ⌘L), and Split View; the toggle first while the sidebar is
      hidden. Split panes get close, and the unfocused ones only ← → and the address. The bar takes
      the colour of its page's top-right corner once it loaded (Cra's ToolbarSample), white until
      then. The sidebar keeps only its toggle, and its address field goes. Settings ▸ Toolbar ▸
      "Show full URL when Toolbar is enabled" (`toolbarShowsFullURL`) shows host, path and query.
      Not ported: the developer bar, extensions, the address's menu, the reload menu, and hover
      reveal on unfocused panes
- [x] Pages that move themselves (history.pushState, sign-ins that route in script): the tab, the
      address field and the bars follow the page's URL as it changes, not only on a navigation; a
      tab whose page title has no letter or digit ("-") shows its address (host and path) instead
- [x] Toolbar auto-hide (Cra's ToolbarAutoHide, Settings ▸ Toolbar, `autoHideToolbar` and
      `autoHidePeekToolbar`): the bar of a page shown alone floats over the page's top edge, out of
      sight; the pointer resting 0.1 s in the strip at the card's top (6 pt in, up to 4 pt past
      the window) brings it out, and it goes 0.35 s after the pointer left it and 16 pt under it.
      A held mouse button keeps it out. Split panes keep their bars. Peek's bar likewise with its
      own switch, and a Little Window's strip with a third (`autoHideLittleWindowToolbar`): its page
      then takes the whole window inside the rim, and the window's buttons go and come with the
      strip; editing its address keeps it out. Watched at 60 Hz only while a bar floats and
      ebrowser is in front. Not ported: the slide (it fades here), keyboard focus bringing a bar
      out, the find bar following it, and a Little Window's strip coming out while another app is
      in front
- [x] Peek card bar (Arc 1.171's, Cra's PeekBarView): ← → ↻ from the card's edge, the host centred
      with its copy-link glyph, in the page's colour; always shown. Its address opens the command
      bar on the Peek's page. Little Window strip (Cra's LittleChromeTones, #1178): Little Arc's own
      gradient for the appearance the window opened in, never the page's colour, as Arc 1.174.3
      has it (#242438 to #312339 on a dark Mac, #EBECFE to #FEF5F5 on a light one), with Arc's
      inks, a white or black wash for the pill, and the window's buttons drawn for it; the rim
      takes its left colour. "Open in <Space>" names the space in its colour (its accent, else its
      first colour): 72 % of the way to white on the dark strip, darkened until it reads (WCAG 4.5:1)
      on the light one. Its ⌄ (or ⇧⌘O) opens Arc's LittleBrowserMoveMenu (Cra's LittleMoveMenu): a
      244 pt panel 4 pt in from the window's top-right corner, in Arc's navy (or its light menu on a
      light strip), with "Search Spaces…" and a ∧ over 46 pt rows, the space "Open in" names first
      and highlighted, the others in the sidebar's order, each a 26 pt tile in the space's colour
      with its icon (its picture, a PNG Cra stores of at most 384 px; else its SF Symbol, white
      where white reads on the tile and else the tile's colour darkened to 4.5:1; else its emoji)
      and the name in 13 pt semibold; the list scrolls past 350 pt. Typing keeps the
      spaces whose names hold it ("No results" otherwise), ↑ ↓ and the pointer move the highlight,
      Return or a click moves the page there, Esc, the ∧ or a click elsewhere closes it; no ⌄ with
      one space
- [x] Default browser: the bundle takes http and https links; Settings ▸ General ▸ Make Default
      asks macOS (it confirms with you), as Cra does, and says who opens links now. Links from
      other apps go where Air Traffic Control says: its routes, else Settings ▸ Links ▸ "Links
      from Other Apps" (a Little Window, as in Arc, or a new tab). Links that start the
      app wait for its window. From outside, only web pages and files of the kinds Info.plist
      lists open: HTML and XHTML pages, and PDFs as an alternative to Preview (as in Cra). A file
      loads with read access to its folder, so what is saved next to it comes too; WebKit still
      keeps its scripts from reading other files, and web pages never reach a file this way
- [x] History from Arc (Settings ▸ Import ▸ History): every profile's History read from a copy,
      no key needed. Cra copies Chromium's whole History into its own Chromium profile and merges
      the 1000 most typed addresses into history.json (ImportedTypedHistory); ebrowser has no
      Chromium, and history.json keeps 5000 pages, so the typed addresses merge as in Cra (under
      their root page, so the bar completes them) and the most recently visited pages come with
      them, up to that limit. Hidden pages, pages not on the web and addresses with a user name or
      password stay out; counts and the last visit only grow, a title fills only an empty one, so
      importing again changes nothing. `fixtures/make-arc-history.py` writes the made-up database
- [x] Several logins for one site: the fill question ("Fill in a saved login for example.com?")
      lists every account saved for it, newest first, the one whose user is typed (else the newest)
      chosen; only the account chosen when Fill is pressed has its password read. (Cra uses
      Chromium's own list under the field; WebKit has none.)
- [x] Air Traffic Control (Cra's AirTrafficControlView and LinkRouting): Settings ▸ Links ▸ Air
      Traffic Control… is Arc's sheet, New Route over the routes ("🔗 URL [Contains | Is equal
      to] [text] ⊖" and "↳ Open in [Most Recent Space | a space | Little Window]", a Little
      Window naming its space below) and Default under them; checked in order, the first match
      wins. A URL typed in ⌘T that a route sends to a space opens there and the window follows
      (Arc 1.173); a new tab a page's link opens goes to its route's space too (Cra #868, the
      first address only). Import from Arc brings StorableLinkRouting.json with the spaces, its
      routes to a space going to the one made for it
- [ ] Passwords: passkeys (WKWebView needs Apple's managed entitlement
      `com.apple.developer.web-browser.public-key-credential` and a Developer ID provisioning
      profile for `no.wirelabs.ebrowser`: requested, waiting for Apple); import from Dia
- [x] Profiles (Arc's, after Cra's pane and WebKitStores): each profile's pages keep their cookies,
      site storage and cache in a WebKit store of their own (Default keeps WebKit's default one,
      where Arc's cookies went); Settings ▸ Profiles lists them with how many spaces use each,
      makes, renames (Default too) and deletes them (only while no space uses one, its data going
      with it), and moves each space onto one, its pages loading again there; a Peek opens in its
      tab's profile, and New Space takes the profile of the space it was made from. Saved
      passwords belong to the profile they were saved on, and only its pages are offered them;
      Settings ▸ Passwords names the profile of any but Default's. Import from Arc puts each
      space on the profile of its Arc profile's name (Local State's), made when there's none,
      and each Arc profile's passwords, history and cookies go there too (the cookies into
      that profile's WebKit store). Under each profile but Default, Settings ▸ Profiles sets
      its own search engine and archive time, each "Same as Default" until chosen (a space's
      own engine still comes first). A Little Window's page loads on the profile of the space
      it would open in, and once there is a profile besides Default its strip names that
      profile before the address. Not yet: moving a page to a space on another profile
      keeps its first profile's sign-ins (Cra's LittleProfileChange)
- [x] Settings ▸ Advanced (the command bar's site colour, its Recent tabs and Results rows, only this space's tabs, Start on a new tab, Export spaces and pinned tabs as a bookmarks file, the version and data folder), Privacy (Always use secure connections with Cra's warning before a public http site; Clear browsing data for the shown space's profile from the last hour to all time; what ebrowser sends) and Icon (your own picture in the Dock, or the default) (Cra's AdvancedPane, PrivacyPane, SidebarExport, BrowsingDataClear)
- [x] Settings ▸ Privacy ▸ Block ads and trackers after Cra: the built-in lists (AdAway and Anudeep's
      Blacklist, in the app, nothing downloaded) as WebKit content-blocker lists, a listed domain
      and its subdomains blocked when another site loads it, never on its own site; compiled in
      the background into the data folder's Blocklists/WebKit and kept across launches, so
      restored pages block from their first load; View ▸ Ad Blocking on This Site pauses a site
      (Cra's pausedFilterHosts) from its next load (`WebKitContentRules`, `BlocklistRules`,
      `WebKitContentBlocking`)
- [x] The site menu: sliders at the end of the sidebar's address field, there with a web page
      (Arc's Site Control Center, as a menu): the site and its connection, Copy URL, Developer Mode,
      Ad Blocking ("Off · Reload page") and Automatic Picture-In-Picture for the site, and Clear
      Cache, Clear Cookies and Clear Site Data from the page's data store (the last loads the page
      again past the cache), each with a toast
- [x] Automatic Picture in Picture: a video playing in a tab you leave goes into its own window
      (Settings ▸ Tabs, per site in the site menu; a space switch only with "Also when you switch
      spaces"), and comes home when its tab is shown again
- [x] Composed app icons (Settings ▸ Icon ▸ Mark and background, after Cra's AppIconComposition):
      ebrowser's own "e" in White, Ink, Violet or Gold on Classic, Auto (sand in Light, midnight
      in Dark, drawn again when the appearance changes), Sand, Silver, Midnight, Blue, Violet,
      Forest, Amber or Coral; drawn in the app for the Dock and the app switcher (Finder keeps the
      app's icon), a picture of one's own taking its place (`app_icon`)
- [x] Keep ebrowser in the menu bar (Settings ▸ Advanced, Cra's, not in Arc): an item in the menu
      bar with Open ebrowser, New Little Window, Settings… and Quit; ⌘Q then closes the Little
      Windows and Settings, puts the window away and leaves the Dock, and closing the window
      doesn't quit; the window comes back from the item or the Dock; a quit from another app (a
      logout) quits
- [x] My filters (Settings ▸ Privacy ▸ Custom filters): the person's own rules in Adblock syntax,
      saved with Save Changes and counted under the field, blocking from the pages' next load
      whether or not the built-in lists are on ("Use my filters"): domains and `||host^` (with
      `$third-party`/`$first-party`), address patterns and `/regex/`, `@@` exceptions and
      `@@||site^$document`, `##selector` hiding on named sites (`~site` left out) or everywhere;
      rules with other options, `#@#`, scriptlets and procedural selectors are left out
      (`my_filters`)
- [ ] Settings: Strict blocking and Advanced… block lists (EasyList, EasyPrivacy and Cra's catalogue
      are downloaded: not yet decided), Standard's YouTube rules (fetched from uBlock Origin's
      lists), cookie banners, fingerprinting protection; DNS over HTTPS, Translation. The site menu's Arc parts: Share, Capture, New
      Boost and extension tiles
- [ ] Easels, Boosts, ...
- [x] App bundle (`.app`), signed with a Developer ID, notarized and stapled (see Building)
- [x] Icons from the web are decoded in a sandbox: the app starts itself again as a helper
      (`--icon-decoder`), which decodes one tiny PNG, GIF, ICO, JPEG and SVG so ImageIO has its
      decoders loaded, then shuts itself into a sandbox that denies everything (no files, no
      network, no other processes) and turns the bytes it is sent into PNGs. Only a PNG comes
      back; a helper that dies is replaced, and one stuck on an icon for 5 s is killed and the
      icon skipped. Pictures you choose yourself for a space or an icon are still decoded in the
      app
