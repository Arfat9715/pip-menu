# PIP MENU

## v1.3.3 — আসল blur, blur slider, shadow toggle, pin favourite apps

- **Blur এখন সত্যিই দেখা যায়:** আগে ঘন কালো tint (alpha 0.85-0.93)
  blurred wallpaper-কে প্রায় পুরো ঢেকে রাখত, তাই menu solid black
  লাগত। এখন tint হালকা (default ~0.58), two-pass smooth blur —
  পেছনের wallpaper Liquid Glass-এর ভেতর দিয়ে স্পষ্ট glow করে,
  সাদা লেখা তবু পরিষ্কার।
- **Blur strength slider:** Settings > Appearance-এ নতুন slider
  (0-100%), সাথে সাথে preview-তে দেখা যাবে।
- **Shadows on/off toggle:** Settings > Appearance > Shadows —
  island আর option-এর সব shadow একসাথে on/off।
- **Pin favourite apps:** menu-র **ডানদিকে vertical PINNED column**
  (ওপর থেকে নিচে) — column-এর "Pin app" tile অথবা Settings >
  Pinned apps থেকে Browse করে app pin করুন। Pinned app-গুলো
  column-এ icon+নাম tile হয়ে থাকবে, click করলেই খুলবে।
  Unpin করলে সরে যাবে। সর্বোচ্চ ১০টা।

## v1.3.2 — ওপরে সাদা shade নেই, shadow এখন option-এর নিচে

- **সাদা shade strip বাদ:** island-এর ওপরের সাদা specular sheen band
  আর top-arc glint সরিয়ে দেওয়া হয়েছে — ওগুলোই প্রতিটা island-এর
  ওপরে সাদা সাদা strip-এর মতো দেখাচ্ছিল।
- **Soft shadow option-এর নিচে:** hover করা option, quick tile,
  search box আর submenu option-এর নিচে এখন নরম drop shadow —
  depth আসবে shadow থেকে, ওপরে সাদা রং থেকে নয়।
- **Recycle Bin সরাসরি delete নয়:** এখন "Recycle Bin" submenu —
  আগে **Open Recycle Bin** (দেখে নেওয়ার জন্য), তারপর
  **Empty Recycle Bin...**, আর সেটাতেও confirmation (default No)
  না দিলে কিছুই delete হবে না।
- Search-এর transparent Liquid Glass আর app-এ নাম (by Mohammad
  Arafat / @Arfat9715) আগের মতোই আছে।

## v1.3.1 — Search box এখন আসল Liquid Glass

- **Search transparent glass:** search box-এর opaque সাদা/কালো background
  বাদ। এখন শুধু হালকা transparent tint, তাই পেছনের blurred wallpaper
  search box-এর ভেতর দিয়েও দেখা যায় — পুরো menu-র মতোই Liquid Glass blur।

## v1.3 — crash fix, পুরোপুরি replace, smooth spring, নতুন logo

- **Wallpaper crash fix:** thumbnail bitmap-এর double-free ঠিক করা হয়েছে
  (আগে Next wallpaper hover করলে app বন্ধ হয়ে যেত)। এখন thumbnail
  GDI+ scaled decode-এ আসে, বড়/নষ্ট file skip হয়, কোনো অবস্থাতেই
  wallpaper panel app মারতে পারবে না।
- **Windows menu পুরোপুরি replaced:** desktop-এর খালি জায়গায় যত দ্রুতই
  right-click করুন, PIP MENU-ই আসবে — swallow-first hook, window-class
  দিয়ে desktop চেনা, cached icon rect দিয়ে সিদ্ধান্ত। শুধু icon-এর
  ওপর click করলে আসল Windows icon menu আসবে।
- **Pop animation বাদ:** smooth premium spring (fade + হালকা rise,
  overshoot নেই), প্রথম frame থেকেই click করা যায়।
- **আরো fast:** backdrop blur downscale-first, cached model/canvas,
  settings slider drag-এ আর lag নেই। Log-এ right-click → first frame ms।
- **নতুন PIP MENU logo:** floating islands + cursor, tray/EXE/About-এ।
- **Settings optimized:** cached paint canvas, instant live preview।

## v1.2 — ঘন কালো glass, সব feedback ঠিক করা

v1.1 কাজ করছিল, কিন্তু রং হালকা ছিল, সাদা লেখা স্পষ্ট দেখা যাচ্ছিল না।
v1.2-এ আপনার সব feedback ঠিক করা হয়েছে:

- **PIP BAR-এর মতোই ঘন কালো:** PIP BAR taskbar-এর আসল tint value
  (Dark preset strength 0.85, ওপরে alpha 0.85 → নিচে 0.93, প্রায়-কালো
  নীলচে tint) হুবহু ব্যবহার করা হয়েছে — menu আর taskbar পাশাপাশি একই
  দেখাবে। সাদা wallpaper-এর ওপরেও সাদা লেখার contrast 11:1-এর বেশি।
  পুরনো config থাকলেও v1.2 প্রথমবার Dark + ঘন glass-এ migrate করবে
  (বাকি setting থাকবে)।
- **White border নেই:** island/tile/search/hover — কোথাও সাদা stroke নেই।
  কিনারায় সামান্য fade (feathered edge) দিয়ে wallpaper-এর সাথে মিশে যাবে।
- **নতুন Settings panel:** dark Liquid Glass, বামে sidebar
  (Appearance / Menu items / Shortcuts / About), toggle switch, slider,
  accent colour, আর live preview — বদলালেই সাথে সাথে apply হবে।
- **Search ঠিক:** menu খুললেই/ search box-এ click করলেই focus হবে,
  type করলে live filter, Backspace/Delete/arrow/Enter/Esc সব কাজ করবে।
- **Next wallpaper thumbnail:** hover করলেই wallpaper thumbnail-এর grid
  আসবে, click করলেই সেই wallpaper set হবে; ওপরে "Next (shuffle)"।
- **Screenshot ঠিক:** tile-এ click করলে Snipping Tool region capture
  খুলবে; না থাকলে full-screen ছবি clipboard-এ copy হবে।
- **Copy যোগ + duplicate বাদ:** ওপরের tile এখন Refresh, Copy, Paste,
  Screenshot। Terminal শুধু নিচের menu-তে (submenu সহ)। Refresh/Paste
  নিচের menu থেকে বাদ — এক জিনিস দুইবার নেই, menu ছোটও হয়েছে।
  Desktop icon select করা থাকলে Copy সেই file copy করবে।
- **Fast right-click-এ পুরনো menu আসবে না:** দ্রুত পরপর right-click-এর
  queue/coalesce ঠিক করা হয়েছে; icon নিশ্চিত না হলে পুরনো Windows menu
  কখনো replay হবে না।

**নিরাপদে বন্ধ/সরানো:** tray icon → Exit, অথবা Ctrl+Alt+M pause।
কিছু গড়বড় হলে Task Manager (Ctrl+Shift+Esc) → PipMenu.exe → End task।
সমস্যা হলে `%LOCALAPPDATA%\PIP MENU\log.txt` পাঠাবেন।

---

## v1.1 — v1-এর সমস্যার জন্য দুঃখিত, সব ঠিক করা হয়েছে

v1 test করে আপনি যেসব সমস্যা পেয়েছিলেন — menu item-এ click কাজ না করা,
mouse উল্টাপাল্টা আচরণ করা, icon ঠিক জায়গায় না থাকা, আর background
কালো দেখানো (Liquid Glass না) — সেগুলোর জন্য সত্যিই দুঃখিত। v1.1-এ
প্রতিটা ঠিক করা হয়েছে:

- **Mouse আর উল্টাপাল্টা করবে না:** v1 শুধু right-button ছাড়ার (UP)
  ঘটনাটা আটকে দিত, চাপার (DOWN) ঘটনা Windows পেয়ে যেত — এই mismatch-এই
  mouse-এর আচরণ উল্টে যেত। এখন down+up জোড়া সবসময় একসাথে হয়, আর
  Desktop-এর খালি জায়গার right-click ছাড়া **কোনো mouse ঘটনাই বদলানো
  হয় না** — বাকি সব হুবহু pass-through। Icon-এ right-click করলে আসল
  Windows menu-ই আসবে।
- **Click এখন কাজ করবে:** click কোন item-এ পড়েছে সেটা click-এর
  জায়গা থেকেই হিসাব হয় (আগে hover-এর ওপর নির্ভর ছিল), আর পুরো
  island-টাই click-যোগ্য।
- **Dark Liquid Glass:** default এখন dark blur glass — wallpaper-এর
  রঙ blur হয়ে ভেতর দিয়ে জ্বলবে, solid কালো নয়। Settings থেকে
  Light/Auto-ও করা যাবে।
- **Filled icon:** Microsoft Fluent UI System Icons-এর filled variant
  (MIT licence), EXE-র ভেতরেই embed করা, সব একই size/padding/alignment-এ।
- **Animation:** click-এর জায়গা থেকে spring হয়ে খুলবে, তিনটা island
  একটার পর একটা আসবে, hover highlight glide করবে।
- **Fail-safe:** mouse hook আলাদা thread-এ, কোনো সমস্যা হলে watchdog
  নিজে থেকে interception বন্ধ করে দেবে — mouse কখনো আটকে থাকবে না।
  Keyboard hook একদমই নেই।

**নিরাপদে বন্ধ/সরানো:** tray icon → Exit PIP MENU, অথবা Ctrl+Alt+M
চাপলে pause। কিছু গড়বড় মনে হলে Task Manager (Ctrl+Shift+Esc) →
PipMenu.exe → End task — সাথে সাথে সব আগের মতো হয়ে যাবে। তারপর
folder-টা delete করলেই পুরোপুরি সরানো হয়ে যাবে (কিছু install হয় না)।

---
Windows desktop (home screen)-এর right-click menu-র জন্য Liquid Glass
**Floating Islands** স্টাইলের একটি replacement — Smooth / PIP BAR-এর
স্টাইলে, spring animation, search box, quick tiles আর সবকিছু একটাই
menu-তে। কোনো "Show more options" নেই, icon-only row নেই, আর promoted /
AI junk entry-ও নেই।

**একটাই EXE — double-click করলেই সবকিছু নিজে নিজে connect হয়ে যাবে।**
কোনো installer নেই, download নেই, internet লাগবে না, পাশে extra DLL
লাগবে না, VC++ runtime-ও লাগবে না। যা যা দরকার (desktop folder, icon,
wallpaper, clipboard, recycle bin, known folder) সব Windows থেকেই live
পড়ে নেয়। প্রথমবার চালালে `%LOCALAPPDATA%\PIP MENU`-তে config আর log
file নিজে নিজে তৈরি হয়ে যাবে। Connect হতে না পারলে চুপ করে fail না
করে পরিষ্কার message দেখাবে।

**Speed-এর জন্য বানানো:** startup-এই window, font, icon আর shadow তৈরি
করে রাখা হয়, right-click-এর পথে কোনো file/registry কাজ হয় না, menu
বন্ধ থাকলে কোনো polling timer চলে না। লক্ষ্য: right-click-এর পর প্রথম
frame ~50 ms-এর মধ্যে (এটা design target, আপনার PC-তে মাপা guarantee
নয় — `log.txt`-তে আসল startup আর right-click-to-frame সময় লেখা থাকে,
নিজে check করতে পারবেন)। Spring animation চলার মধ্যেও item-এ click
করা যায়। Default density Compact, যাতে menu বেশি লম্বা না লাগে।

Desktop-এর **খালি জায়গায়** right-click করলেই PIP MENU খুলবে।
কোনো **desktop icon-এর ওপর** right-click করলে আগের মতোই আসল Windows
menu আসবে (Open, Delete, Rename…)। File Explorer, taskbar আর app-গুলোর
menu-তে কোনো হাত দেওয়া হয় না।

## চালানো / টেস্ট করা

1. `PipMenu.zip` যেকোনো জায়গায় unzip করুন (যেমন Desktop বা Documents-এ)।
2. **PipMenu.exe**-তে double-click করুন। Exe-টা unsigned বলে Windows
   SmartScreen সতর্কবার্তা দেখাতে পারে: **More info → Run anyway**-তে
   click করুন।
3. একটা welcome balloon আসবে আর system tray-তে PIP MENU-র icon বসবে।
4. Desktop-এর খালি জায়গায় right-click করুন — glass islands menu খুলবে।
5. কোনো desktop icon-এ right-click করুন — আসল Windows menu-ই আসার কথা।
6. বন্ধ করতে: tray icon → **Exit PIP MENU**। **Ctrl+Alt+M** চাপলে
   pause / resume হবে।

PIP MENU কিছু install করে না, আর স্থায়ীভাবে কিছু বদলায়ও না।
ঐচ্ছিক "Start with Windows" (default অবস্থায় off) চালু করলে শুধু
একটা HKCU Run entry যোগ হয়।

## মেনুতে কী কী আছে

- **Search box** — টাইপ করলেই action-গুলো live filter হয়ে যাবে।
  Esc চাপলে লেখা মুছবে, আবার Esc চাপলে menu বন্ধ হবে।
- **Quick tiles** — Refresh, Paste, Screenshot, Terminal।
- **View** — Large / Medium / Small icons, Show desktop icons,
  Auto arrange।
- **Sort by** — Name, Size, Item type, Date modified।
- **Refresh, Paste** (file বা copy করা image; clipboard খালি থাকলে
  greyed out থাকবে), **Undo Delete, Select all icons**।
- **Open in Terminal** — Windows Terminal / PowerShell / Command Prompt /
  Windows Terminal (Admin), Desktop folder-এ খুলবে।
- **New** — Folder, Shortcut, Text, Markdown, HTML, Bitmap image,
  Compressed (zipped) Folder। Desktop-এই তৈরি হবে, প্রতিবার unique
  নামে।
- **Go To** — Downloads, Documents, Pictures, Desktop, Home, This PC।
- **Clipboard history** (Win+V), **Recent files**, **Copy desktop path**।
- **Next wallpaper** — আপনার বর্তমান wallpaper যে folder-এ আছে, সেই
  folder-এর পরের ছবিটা বসবে (আগে একটা folder-এ কয়েকটা ছবি রেখে
  সেখান থেকে একটাকে wallpaper করে নিন)।
- **Personalize, Display settings**।
- **Empty Recycle Bin** — কয়টা item আছে তা দেখাবে আর আগে জিজ্ঞেস করবে।
- **System Tools** — Task Manager, Device Manager, Services,
  Disk Cleanup, Registry Editor।
- **Power** — Lock, Sleep, Restart, Shut down (Sleep / Restart /
  Shut down-এর আগে confirmation চাইবে)।
- **My shortcuts** — আপনার নিজের app / folder / URL, settings থেকে
  যোগ করা যায়।

Keyboard: arrow key + Enter, Esc, টাইপ করে search,
**Alt+underlined letter** access key, আর menu-র ভেতরে
Ctrl+V / Ctrl+Z / Ctrl+A।

## Settings

Tray icon → **PIP MENU settings…** (অথবা tray icon-এ double-click):

- Enable / disable, search box on / off, animation on / off + speed,
  glass blur on / off, glass opacity, accent colour।
- **Menu density**: Comfortable অথবা Compact (laptop screen-এর জন্য)।
- **যেকোনো menu item hide করুন** checkbox দিয়ে — registry edit ছাড়াই
  menu পরিষ্কার রাখুন।
- **My shortcuts**: নিজের app, folder বা web address যোগ / বাদ দিন
  (name + path, Browse button-ও আছে)। এগুলো নিজস্ব একটা island-এ
  দেখাবে।
- Start with Windows on / off।

Settings সেভ থাকে `%LOCALAPPDATA%\PIP MENU\config.ini`-তে,
আর একই folder-এ `log.txt`-তে log থাকে।

## জানা সীমাবদ্ধতা (সৎ তালিকা)

- এটা প্রথম build, cross-compile করা, আর developer এখনো আসল Windows
  desktop-এ runtime-test করেননি — আপনি যা দেখেন, দয়া করে জানাবেন।
- View-এর icon size / auto-arrange আর Sort by shell-এর desktop view
  settings ব্যবহার করে; কিছু Windows build-এ পরিবর্তনটা পুরোপুরি
  কার্যকর হতে Explorer-এর desktop refresh লাগতে পারে (PIP MENU নিজেই
  refresh করে দেয়, কিন্তু কিছু না বদলালে একবার sign out / in করুন
  অথবা Explorer restart করুন)।
- "Next wallpaper" বর্তমান wallpaper-এর folder-এর ছবিগুলো একে একে
  ঘুরিয়ে বসায়; এটা Windows slideshow / Spotlight rotation নিয়ন্ত্রণ
  করে না।
- Glass blur হলো menu-র পেছনে যা আছে তার একটা blurred snapshot
  (context menu খোলা থাকা অবস্থায় desktop নড়ে না, তাই দেখতে live
  acrylic-র মতোই লাগে)। Settings থেকে off করলে plain translucent
  glass পাবেন।
- New item তৈরি হয়, কিন্তু নাম edit করা আপনাআপনি শুরু হয় না;
  যথারীতি F2 চেপে rename করুন।
- শুধু desktop-এর খালি জায়গার menu-টাই বদলানো হয়। Icon, folder,
  taskbar আর app-এর ভেতরের menu ইচ্ছে করেই Windows যেমন বানিয়েছে
  তেমনই রাখা হয়েছে।

## সম্পূর্ণভাবে সরিয়ে ফেলা

1. Tray icon → Exit PIP MENU (অথবা `PipMenu.exe --exit` চালান)।
2. `PipMenu.exe` delete করুন।
3. ঐচ্ছিক: `%LOCALAPPDATA%\PIP MENU` delete করুন, আর "Start with
   Windows" চালু করে থাকলে exit করার আগে settings থেকে সেটা off
   করুন (অথবা `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`-এর
   নিচে থাকা `PIP MENU` value-টা delete করুন)।

## Source থেকে Build করা

PIP MENU একটা Rust app। Rust / cargo দিয়ে build করুন:

```sh
cargo build --release --target x86_64-pc-windows-gnu
```

Copyright © 2026 Arfat9715. GPL-3.0 (LICENSE দেখুন)।
Design-এর বিস্তারিত: DESIGN.md দেখুন।
