/**
 * Persian for the inline copy in pages/Settings.tsx, keyed by the
 * English source string passed to tr(). Proper names (Auto, Tor,
 * Aether, Psiphon, Proton VPN, Lantern, Xray, sing-box, WireGuard,
 * Hysteria2, Duru VPN…) stay Latin inside the Persian text.
 */
export const dict: Record<string, string> = {
  // Panel titles and connection modes
  "Connection Mode": "حالت اتصال",
  "Tor Circuits": "مدارهای Tor",
  "Connection Behavior": "رفتار اتصال",
  "Local Proxy": "پروکسی محلی",
  Configuration: "پیکربندی",
  "System Tunnel": "تونل سیستمی",
  "Tor Bridges": "پل‌های Tor",
  Bypass: "استثناها",
  "App Updates": "به‌روزرسانی برنامه",
  Feedback: "بازخورد",
  "Service Access": "دسترسی به سرویس‌ها",
  Appearance: "ظاهر",
  "Graph Rotation": "چرخش نمودار",
  "DNS Service": "سرویس DNS",
  "IP Leak Protection": "محافظت از نشت IP",
  "Internet Kill Switch": "قطع اضطراری اینترنت",
  "About Duru VPN": "درباره Duru VPN",
  "Pair & Share": "جفت‌سازی و اشتراک‌گذاری",
  "Share Duru VPN": "اشتراک‌گذاری Duru VPN",
  Subscriptions: "اشتراک‌ها",
  Chain: "زنجیره‌ای",

  // Settings index
  Settings: "تنظیمات",
  Connection: "اتصال",
  Privacy: "حریم خصوصی",
  Sharing: "اشتراک‌گذاری",
  Personalization: "شخصی‌سازی",
  "Diagnostics and support": "عیب‌یابی و پشتیبانی",
  On: "روشن",
  Off: "خاموش",
  "QR code": "کد QR",
  "View Logs": "مشاهده لاگ‌ها",
  "Discard changes": "لغو تغییرات",
  "{n} VPN only": "{n} برنامه با VPN",
  "{n} selected": "{n} انتخاب‌شده",
  "{n} + LAN": "{n} + LAN",
  "{n} configured": "{n} تنظیم‌شده",
  "Windows System Tunnel routes every app and requires running Duru VPN as administrator. Without it, only apps using the local proxy at {address} are covered and other traffic stays direct.":
    "تونل سیستمی ویندوز همه برنامه‌ها را مسیر‌دهی می‌کند و اجرای Duru VPN با دسترسی مدیر سیستم را لازم دارد. بدون آن، فقط برنامه‌هایی که از پروکسی محلی در {address} استفاده می‌کنند پوشش دارند و بقیه ترافیک مستقیم می‌ماند.",

  // About
  " · Browser preview": " · پیش‌نمایش مرورگر",
  "Open-source VPN client for Android, Linux and Windows. Auto races Tor, Aether and the Psiphon, Proton VPN and subscription engines you have configured, using speed, latency and recent failures; Lantern and chains are manual only.":
    "کلاینت VPN متن‌باز برای Android و Linux و Windows. حالت Auto میان Tor و Aether و موتورهای Psiphon و Proton VPN و اشتراک‌هایی که تنظیم کرده‌اید مسابقه می‌دهد و بر اساس سرعت، تأخیر و خطاهای اخیر انتخاب می‌کند؛ Lantern و زنجیره‌ها فقط دستی‌اند.",
  "In Connection Mode, choose Tor, Aether, Psiphon, Proton VPN, experimental Lantern, a DNS tunnel for networks where only DNS works, or a subscription powered by Xray or sing-box, or chain up to three compatible engines.":
    "در حالت اتصال، Tor یا Aether یا Psiphon یا Proton VPN یا Lantern آزمایشی یا یک تونل DNS برای شبکه‌هایی که فقط DNS در آن‌ها کار می‌کند یا اشتراکی با Xray یا sing-box را انتخاب کنید، یا تا سه موتور سازگار را زنجیره کنید.",
  "Source code · AGPL-3.0-only": "کد منبع · AGPL-3.0-only",
  "Copy project link": "کپی لینک پروژه",

  // Bypass tabs and lockdown note
  Services: "سرویس‌ها",
  Apps: "برنامه‌ها",
  "Android is blocking connections outside the VPN. Excluded apps may have no internet access.":
    "Android اتصال‌های خارج از VPN را می‌بندد. برنامه‌های مستثنا ممکن است اینترنت نداشته باشند.",

  // Connection mode
  "Connection mode": "حالت اتصال",
  Experimental: "آزمایشی",
  "Choose the entry and exit. Changes apply when all required profiles are ready.":
    "ورود و خروج را انتخاب کنید. تغییرات وقتی اعمال می‌شوند که همه پروفایل‌های لازم آماده باشند.",
  "Use a WireGuard profile from your Proton account.":
    "از پروفایل WireGuard حساب Proton خود استفاده کنید.",
  "Radiance connects with a persistent device ID, to Smart Location or the country chosen below. Free access and limits depend on Lantern. First connection can take several minutes while Lantern fetches its configuration.":
    "Radiance با یک شناسه دستگاه ثابت وصل می‌شود؛ به Smart Location یا کشوری که پایین انتخاب می‌کنید. دسترسی رایگان و محدودیت‌ها به Lantern بستگی دارد. اتصال اول، تا وقتی Lantern پیکربندی‌اش را بگیرد، ممکن است چند دقیقه طول بکشد.",
  "Duru chooses Xray or sing-box for each server in a mixed list.":
    "Duru برای هر سرور در فهرست ترکیبی، Xray یا sing-box را انتخاب می‌کند.",
  "Races Tor (direct and bridges), Aether, and the Psiphon, Proton VPN and subscription engines you have configured; Lantern and chains are manual only. Auto measures speed, timing variation and recent failures through Cloudflare and example.com. A manually pinned Tor bridge or protected SOCKS listener keeps Auto on Tor. Choose Tor for Tor-only routing.":
    "میان Tor (مستقیم و پل‌ها)، Aether و موتورهای Psiphon و Proton VPN و اشتراک‌هایی که تنظیم کرده‌اید مسابقه می‌دهد؛ Lantern و زنجیره‌ها فقط دستی‌اند. Auto سرعت، نوسان زمان‌بندی و خطاهای اخیر را از راه Cloudflare و example.com می‌سنجد. پل Tor دستیِ ثابت یا شنونده SOCKS محافظت‌شده، Auto را روی Tor نگه می‌دارد. برای مسیریابی فقط با Tor، گزینه Tor را انتخاب کنید.",
  "Uses the signed built-in Psiphon list by default. Allow up to three minutes.":
    "به‌طور پیش‌فرض از فهرست داخلی امضاشده Psiphon استفاده می‌کند. تا سه دقیقه صبر کنید.",

  // Chain builder
  "Place subscriptions with TUIC, Hysteria2 or WireGuard first; they need UDP and cannot follow another hop. Proton VPN needs UDP. Place it first or directly after Aether; it cannot follow Lantern. Lantern can be the entry or exit hop; its first connection in a chain can take several minutes. Chains use standalone Aether and select MASQUE when it follows another engine.":
    "اشتراک‌های TUIC و Hysteria2 و WireGuard را اول بگذارید؛ به UDP نیاز دارند و نمی‌توانند بعد از حلقه دیگری بیایند. Proton VPN به UDP نیاز دارد؛ آن را اول یا بلافاصله بعد از Aether بگذارید و نمی‌تواند بعد از Lantern بیاید. Lantern می‌تواند حلقه ورود یا خروج باشد؛ اتصال اول آن در زنجیره ممکن است چند دقیقه طول بکشد. زنجیره‌ها از Aether مستقل استفاده می‌کنند و وقتی بعد از موتور دیگری می‌آید MASQUE را انتخاب می‌کنند.",
  "Place Tor first when using bridges.":
    "هنگام استفاده از پل‌ها، Tor را اول بگذارید.",
  "Linux system tunneling supports Aether → Proton VPN. Other chains use the local proxy.":
    "تونل سیستمی Linux از Aether → Proton VPN پشتیبانی می‌کند. بقیه زنجیره‌ها از پروکسی محلی استفاده می‌کنند.",
  "Windows System Tunnel requires administrator. With it off, chains use the local proxy at {address}.":
    "تونل سیستمی ویندوز به دسترسی مدیر سیستم نیاز دارد. وقتی خاموش است، زنجیره‌ها از پروکسی محلی در {address} استفاده می‌کنند.",
  "Use {route}": "استفاده از {route}",
  "Turn off System Tunnel to test Lantern in local proxy mode.":
    "برای تست Lantern در حالت پروکسی محلی، تونل سیستمی را خاموش کنید.",
  "Import another list before connecting.":
    "پیش از اتصال، فهرست دیگری وارد کنید.",

  // Proton
  "Select Done to apply the new route after choosing a Proton server.":
    "تا وقتی سرور Proton را انتخاب می‌کنید، مسیر فعلی‌تان متصل می‌ماند.",
  "Use installed Proton profile": "استفاده از پروفایل نصب‌شده Proton",
  "Replace Proton VPN profile": "جایگزینی پروفایل Proton VPN",
  "Proton VPN profile": "پروفایل Proton VPN",
  "Profile installed. Import another file to change servers.":
    "پروفایل نصب شده است. برای تغییر سرور، فایل دیگری وارد کنید.",
  "In your Proton VPN account, open Downloads → WireGuard configuration. Generate a full-tunnel profile and choose its .conf file here.":
    "در حساب Proton VPN خود، Downloads ← WireGuard configuration را باز کنید. یک پروفایل تمام‌تونل بسازید و فایل .conf آن را اینجا انتخاب کنید.",
  "Your private key stays in a local file.":
    "کلید خصوصی شما در یک فایل محلی می‌ماند.",
  "Use Aether → Proton VPN": "استفاده از Aether → Proton VPN",
  "The profile exceeds 32 KiB.": "پروفایل از 32 KiB بزرگ‌تر است.",

  // Psiphon
  "Use built-in list and back up custom profile":
    "استفاده از فهرست داخلی و پشتیبان‌گیری از پروفایل سفارشی",
  "Use a custom Psiphon profile": "استفاده از پروفایل سفارشی Psiphon",
  "Provider profile (JSON)": "پروفایل ارائه‌دهنده (JSON)",
  "Choose a provider JSON file": "انتخاب فایل JSON ارائه‌دهنده",
  "Embedded server list (optional)": "فهرست سرور داخلی (اختیاری)",
  "Use configuration and server entries from a provider you trust. They are stored on this device.":
    "از پیکربندی و سرورهای ارائه‌دهنده‌ای استفاده کنید که به آن اعتماد دارید. روی همین دستگاه ذخیره می‌شوند.",
  "Importing…": "در حال وارد کردن…",
  "Import Psiphon profile": "وارد کردن پروفایل Psiphon",
  "Import and use Psiphon": "وارد کردن و استفاده از Psiphon",

  // Placeholders that are words, not formats
  auto: "خودکار",

  // System Tunnel (Windows copy)
  "Route every app on this PC through the VPN (sing-box / Wintun), not only proxy-aware ones.":
    "همه برنامه‌های این رایانه را از VPN رد کنید (sing-box / Wintun)، نه فقط برنامه‌های سازگار با پروکسی.",
  "Block traffic outside the System Tunnel while it is up, including during route failures.":
    "ترافیک خارج از تونل سیستمی را تا وقتی بالا است ببند، از جمله هنگام خطای مسیر.",
  "Local proxy mode: set your browser or app to SOCKS5 at {address} and enable proxy DNS in the browser. Other traffic stays direct.":
    "حالت پروکسی محلی: مرورگر یا برنامه را روی SOCKS5 در {address} تنظیم کنید و DNS پروکسی را در مرورگر فعال کنید. بقیه ترافیک مستقیم می‌ماند.",
  "System Tunnel did not start: {error}":
    "تونل سیستمی شروع نشد: {error}",
  "Windows administrator approval is required; reconnect and approve the prompt.":
    "تأیید مدیر سیستم ویندوز لازم است؛ دوباره وصل شوید و پنجره تأیید را بپذیرید.",
  "System Tunnel is not active, so only proxy-aware apps are covered. Copy diagnostics below or check the Logs page for the exact error.":
    "تونل سیستمی فعال نیست، پس فقط برنامه‌های سازگار با پروکسی پوشش داده می‌شوند. برای خطای دقیق، تشخیص زیر را کپی کنید یا صفحه گزارش‌ها را ببینید.",
  "Connection diagnostics": "تشخیص اتصال",
  "Version, platform, elevation, tunnel state and the last error — for bug reports. No settings or secrets.":
    "نسخه، سکو، سطح دسترسی، وضعیت تونل و آخرین خطا — برای گزارش اشکال. بدون تنظیمات یا اطلاعات محرمانه.",
  "Copy diagnostics": "کپی تشخیص",

  // Network bypass (desktop)
  "Network Bypass": "استثنای شبکه",
  "Keep local networks and chosen IP ranges outside the System Tunnel.":
    "شبکه‌های محلی و بازه‌های IP انتخابی را بیرون از تونل سیستمی نگه دارید.",
  "Bypass local networks": "استثنای شبکه‌های محلی",
  "Reach printers, routers and LAN devices directly.":
    "به چاپگرها، روترها و دستگاه‌های LAN مستقیم دسترسی داشته باشید.",
  "IP addresses or CIDRs · one per line": "آدرس‌های IP یا CIDR · هر کدام در یک خط",
  "Applies when System Tunnel is enabled. Private ranges are controlled by the switch above.":
    "وقتی تونل سیستمی فعال است اعمال می‌شود. بازه‌های خصوصی با کلید بالا کنترل می‌شوند.",

  // Tor bridges
  "Total bridges": "کل پل‌ها",
  "Verified · 24h": "تأییدشده · ۲۴ ساعت",
  "From feeds": "از فیدها",
  "{n} h": "{n} ساعت",
  "{n} m": "{n} دقیقه",
  network: "شبکه",
  "Search bridges": "جستجوی پل‌ها",
  "Bridge health": "سلامت پل",
  "All ({n})": "همه ({n})",
  Untested: "تست‌نشده",
  Unavailable: "در دسترس نیست",
  "Onionoo relay": "رله Onionoo",
  "Moat built-in": "Moat داخلی",
  Pinned: "ثابت‌شده",
  "Auto pick": "انتخاب Auto",
  "{successes}/{attempts} successful · {age}m ago":
    "{successes} از {attempts} موفق · {age} دقیقه پیش",
  "Report unavailable": "گزارش در دسترس نیست",
  "Loading bridges…": "در حال بارگذاری پل‌ها…",
  "No matching bridges": "پل منطبقی نیست",
  "{label} {seconds}s": "{label} {seconds} ثانیه",
  "{label} {ms}ms": "{label} {ms} میلی‌ثانیه",
};
