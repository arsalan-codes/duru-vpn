/**
 * Persian for the inline copy in components/Services.tsx, keyed by the
 * English source string passed to tr(). It also carries the display
 * labels produced by servers.ts (statusLabel, reasonLabel,
 * inputKindLabel, agoLabel): that module is pure and imported directly
 * by the node tests, so it cannot import i18n, and Services.tsx
 * translates its labels at the display point instead.
 */
export const dict: Record<string, string> = {
  // --- labels from servers.ts (translated at the display point) ---
  "Not tested yet": "هنوز تست نشده",
  "Checking…": "در حال بررسی…",
  Healthy: "سالم",
  Slow: "کند",
  Unstable: "ناپایدار",
  Sleeping: "خوابیده",
  "name lookup failed": "پیدا کردن نام سرور ناموفق بود",
  "server unreachable": "سرور در دسترس نیست",
  "TLS failed": "TLS ناموفق بود",
  "handshake failed": "دست‌دهی (handshake) ناموفق بود",
  "no HTTP response": "پاسخ HTTP نیامد",
  "timed out": "زمان تمام شد",
  "Subscription link": "لینک اشتراک",
  "Server JSON": "JSON سرور",
  "Encoded subscription": "اشتراک کدگذاری‌شده",
  "Single server config": "کانفیگ یک سرور",
  "Server configs": "کانفیگ‌های سرور",
  never: "هرگز",
  "just now": "همین حالا",
  "{n} min ago": "{n} دقیقه پیش",
  "{n} h ago": "{n} ساعت پیش",
  "{n} d ago": "{n} روز پیش",

  // --- live server list: testing sweep ---
  "Testing is paused while Pause is on.":
    "تا وقتی توقف موقت فعال است، تست انجام نمی‌شود.",
  "Network unreachable — testing skipped, servers unchanged.":
    "شبکه در دسترس نیست — تست انجام نشد و سرورها بدون تغییر ماندند.",
  "Checked {n} server.": "{n} سرور بررسی شد.",
  "Checked {n} servers.": "{n} سرور بررسی شد.",
  "All results are fresh.": "همه نتایج تازه‌اند.",
  "Checking {done} of {planned}…": "در حال بررسی {done} از {planned}…",
  "Testing cancelled after {n} servers.": "تست بعد از {n} سرور لغو شد.",
  "Network unreachable — testing skipped.":
    "شبکه در دسترس نیست — تست انجام نشد.",

  // --- live server list: rows and controls ---
  "List {n}": "فهرست {n}",
  Selected: "انتخاب‌شده",
  "last worked {ago}": "آخرین بار {ago} کار کرد",
  Pending: "در انتظار",
  "Ping {ping} ms · Latency {latency} ms":
    "پینگ {ping} میلی‌ثانیه · تأخیر {latency} میلی‌ثانیه",
  Retest: "تست دوباره",
  "Server choice": "انتخاب سرور",
  "Follow connection mode": "پیروی از حالت اتصال",
  "Automatic · fastest healthy": "خودکار · سریع‌ترین سرور سالم",
  "Manual · selected server": "دستی · سرور انتخاب‌شده",
  "Auto uses healthy servers only, ranked by response time, variation and failures. Dead servers sleep with growing retry delays instead of being retested constantly. Tap a row to pin it manually; a manual choice always overrides sleeping.":
    "Auto فقط از سرورهای سالم استفاده می‌کند و آن‌ها را بر اساس زمان پاسخ، نوسان و خطاها رتبه‌بندی می‌کند. سرورهای مرده به‌جای تست مداوم، با فاصله‌های تلاشِ رو به افزایش می‌خوابند. برای ثابت‌کردن دستی یک سرور روی ردیفش بزنید؛ انتخاب دستی همیشه خوابیدن را نادیده می‌گیرد.",
  "Filter by list": "فیلتر بر اساس فهرست",
  "All · {n}": "همه · {n}",
  "List {n} · {count}": "فهرست {n} · {count}",
  "Find a server or core": "جستجوی سرور یا هسته",
  "Find a server": "جستجوی سرور",
  "Sort servers": "مرتب‌سازی سرورها",
  "Best first": "بهترین اول",
  Ping: "پینگ",
  Latency: "تأخیر",
  Name: "نام",
  "Import order": "ترتیب وارد کردن",
  "Cancel testing": "لغو تست",
  "Test now": "تست کن",
  "{title} servers": "سرورهای {title}",
  Subscription: "اشتراک",
  "No matching servers": "سرور منطبقی نیست",
  "Sleeping · {n} (unreachable, retrying with backoff)":
    "خوابیده · {n} (در دسترس نیستند، با فاصله‌های رو به افزایش دوباره تلاش می‌شود)",
  "Test all sleeping": "تست همه خوابیده‌ها",
  "Ping measures an HTTP round trip through the core. Latency includes TLS verification. A cheap reachability check runs first, so dead servers never start a core.":
    "پینگ زمان رفت‌وبرگشت HTTP از داخل هسته را می‌سنجد. تأخیر شامل بررسی TLS هم هست. اول یک بررسی سبکِ در دسترس بودن انجام می‌شود تا سرورهای مرده هرگز هسته‌ای را روشن نکنند.",

  // --- subscription / server import ---
  "Input exceeds 2 MiB": "ورودی از 2 MiB بزرگ‌تر است",
  "HTTP subscription links are not accepted because they expose the subscription secret. Use the HTTPS link instead.":
    "لینک اشتراک HTTP پذیرفته نمی‌شود، چون راز اشتراک را لو می‌دهد. به‌جای آن از لینک HTTPS استفاده کنید.",
  "Clipboard unavailable. Use manual entry below.":
    "کلیپ‌بورد در دسترس نیست. از ورود دستی در پایین استفاده کنید.",
  "Clipboard is empty. Copy a subscription link or server config first.":
    "کلیپ‌بورد خالی است. اول یک لینک اشتراک یا کانفیگ سرور کپی کنید.",
  "Imported {n} server, {skipped} unsupported skipped. Checking them now…":
    "{n} سرور وارد شد و {skipped} مورد پشتیبانی‌نشده رد شد. در حال بررسی آن‌ها…",
  "Imported {n} servers, {skipped} unsupported skipped. Checking them now…":
    "{n} سرور وارد شد و {skipped} مورد پشتیبانی‌نشده رد شد. در حال بررسی آن‌ها…",
  "Imported {n} server. Checking them now…":
    "{n} سرور وارد شد. در حال بررسی آن‌ها…",
  "Imported {n} servers. Checking them now…":
    "{n} سرور وارد شد. در حال بررسی آن‌ها…",
  "Add subscription": "افزودن اشتراک",
  "Import from clipboard": "وارد کردن از کلیپ‌بورد",
  "Copy an HTTPS subscription link or a server config, then tap once. You will see a short preview before anything is saved. Only import trusted sources; profiles and subscription URLs are stored locally.":
    "یک لینک اشتراک HTTPS یا کانفیگ سرور کپی کنید و یک بار بزنید. پیش از ذخیره هر چیزی، پیش‌نمایش کوتاهی می‌بینید. فقط از منابع معتبر وارد کنید؛ پروفایل‌ها و نشانی‌های اشتراک روی همین دستگاه ذخیره می‌شوند.",
  "{n} server": "{n} سرور",
  "{n} servers": "{n} سرور",
  "{n} unsupported skipped": "{n} مورد پشتیبانی‌نشده رد شد",
  "Already imported. Use Refresh to update this subscription.":
    "قبلاً وارد شده است. برای به‌روزرسانی این اشتراک از «به‌روزرسانی» استفاده کنید.",
  "Subscription refreshed. Checking servers…":
    "اشتراک به‌روز شد. در حال بررسی سرورها…",
  "Refresh it": "به‌روزرسانی کن",
  Cancel: "لغو",
  Import: "وارد کن",
  "The subscription secret is still in your clipboard.":
    "راز اشتراک هنوز در کلیپ‌بورد شماست.",
  "Clipboard cleared.": "کلیپ‌بورد پاک شد.",
  "Could not clear the clipboard here; clear it manually.":
    "اینجا نمی‌شود کلیپ‌بورد را پاک کرد؛ خودتان دستی پاکش کنید.",
  "Clear clipboard": "پاک کردن کلیپ‌بورد",
  "Enter manually or from file": "ورود دستی یا از فایل",
  "Share links, HTTPS subscription or outbound JSON":
    "لینک اشتراک‌گذاری، اشتراک HTTPS یا JSON خروجی",
  "{title} import": "وارد کردن {title}",
  "Load {title} file": "بارگذاری فایل {title}",
  "File exceeds 2 MiB": "فایل از 2 MiB بزرگ‌تر است",
  "Cannot read file": "خواندن فایل ممکن نیست",
  "Imported. Checking servers…": "وارد شد. در حال بررسی سرورها…",
  "Add & use automatically": "افزودن و استفاده خودکار",
  "Import and select": "وارد کن و انتخاب کن",
  "My lists · {n}": "فهرست‌های من · {n}",
  "{kind} {n} · {count} servers": "{kind} {n} · {count} سرور",
  "Local import": "واردشده محلی",
  "{n} unsupported entries skipped": "{n} مورد پشتیبانی‌نشده رد شد",
  Refresh: "به‌روزرسانی",
  "Remove list": "حذف فهرست",
  "Remove this server list from this device?":
    "این فهرست سرور از این دستگاه حذف شود؟",
  "Try up to three other servers from the same list if this one fails":
    "اگر این سرور ناموفق بود، تا سه سرور دیگر از همان فهرست را امتحان کن",
  "Updating servers…": "در حال به‌روزرسانی سرورها…",
  "Working…": "در حال انجام…",

  // --- Proton ---
  "{load}% load": "بار {load}٪",
  "Load unknown": "بار نامشخص",
  "Manual only": "فقط دستی",
  "{n} ms": "{n} میلی‌ثانیه",
  "{n} Mbps": "{n} Mbps",
  "Recent failures": "خطاهای اخیر",
  "Proton VPN account": "حساب Proton VPN",
  "Experimental device sign-in. Approve only your own code at Proton. Your session is stored in an owner-only file on this device and stays signed in until you sign out. Selecting a server saves its WireGuard profile locally until it expires and backs up any manual profile.":
    "ورود آزمایشی با دستگاه. فقط کد خودتان را در Proton تأیید کنید. نشست شما در فایلی با دسترسی فقط مالک روی این دستگاه ذخیره می‌شود و تا وقتی خارج نشوید وارد می‌مانید. انتخاب یک سرور، پروفایل WireGuard آن را تا زمان انقضا روی دستگاه ذخیره می‌کند و از پروفایل دستی شما پشتیبان می‌گیرد.",
  "Use proxy only for sign-in and server updates":
    "فقط برای ورود و به‌روزرسانی سرورها از پروکسی استفاده کن",
  "While connected, opening this list refreshes data older than 15 minutes through your current route. When disconnected, a temporary local proxy can start if direct access fails or proxy-only is checked.":
    "وقتی متصلید، باز کردن این فهرست داده‌های قدیمی‌تر از ۱۵ دقیقه را از مسیر فعلی‌تان تازه می‌کند. وقتی قطعید، اگر دسترسی مستقیم ناموفق باشد یا «فقط پروکسی» فعال باشد، یک پروکسی محلی موقت می‌تواند روشن شود.",
  "Guest session": "نشست مهمان",
  "Guest access requires Proton approval. Duru VPN weighs load and previous connection reliability for eligible free servers and connects when all hops are ready. Place Proton first or immediately after Aether.":
    "دسترسی مهمان به تأیید Proton نیاز دارد. Duru VPN برای سرورهای رایگان واجد شرایط، بار و پایداری اتصال‌های قبلی را می‌سنجد و وقتی همه حلقه‌ها آماده شدند وصل می‌شود. Proton را اول یا بلافاصله بعد از Aether بگذارید.",
  "Connect as guest": "اتصال به‌عنوان مهمان",
  "Get sign-in code": "دریافت کد ورود",
  "Device code": "کد دستگاه",
  "Open Proton sign-in": "باز کردن ورود Proton",
  "I approved the code": "کد را تأیید کردم",
  "Refresh servers": "به‌روزرسانی سرورها",
  "{n} servers · Saved list": "{n} سرور · فهرست ذخیره‌شده",
  "Last updated {date}": "آخرین به‌روزرسانی {date}",
  "Last request via {via}": "آخرین درخواست از راه {via}",
  "Live load unavailable. You can still choose a server or use Automatic.":
    "بار لحظه‌ای در دسترس نیست. هنوز می‌توانید سروری انتخاب کنید یا از حالت خودکار استفاده کنید.",
  "Load reported for {n} servers.": "بار {n} سرور گزارش شده است.",
  "WireGuard profile installed": "پروفایل WireGuard نصب شده است",
  "Proton VPN server": "سرور Proton VPN",
  "Filter by country, city or server name":
    "فیلتر بر اساس کشور، شهر یا نام سرور",
  "⚡ Automatic — best server": "⚡ خودکار — بهترین سرور",
  "No matching servers.": "سرور منطبقی نیست.",
  Recommended: "پیشنهادی",
  "Measured {date}": "سنجیده‌شده در {date}",
  "Sorted by load, startup, speed and reliability. Only recently used tunnels show measured response time and a 32 KiB transfer estimate. Choose a server to pin it.":
    "بر اساس بار، زمان روشن‌شدن، سرعت و پایداری مرتب شده‌اند. فقط تونل‌هایی که اخیراً استفاده شده‌اند زمان پاسخ سنجیده‌شده و برآورد انتقال 32 KiB را نشان می‌دهند. برای ثابت‌کردن یک سرور، آن را انتخاب کنید.",
  "Use best server automatically": "استفاده خودکار از بهترین سرور",
  "Use {name}": "استفاده از {name}",
  "this server": "این سرور",
  "Open Proton WireGuard downloads": "باز کردن دانلودهای WireGuard در Proton",
  "Sign out and remove session profile": "خروج و حذف پروفایل نشست",

  // --- automatic feedback ---
  "Automatic feedback": "بازخورد خودکار",
  "When enabled, Duru VPN publishes diagnostics to one public issue in the Duru VPN repository under your GitHub account. Anyone can see your username, platform, version, selected protocols and recent error counts. Raw logs, server names and profiles stay on your device.":
    "وقتی فعال باشد، Duru VPN اطلاعات تشخیصی را در یک issue عمومی در مخزن Duru VPN و با حساب GitHub شما منتشر می‌کند. هر کسی می‌تواند نام کاربری، پلتفرم، نسخه، پروتکل‌های انتخاب‌شده و شمار خطاهای اخیر شما را ببیند. لاگ‌های خام، نام سرورها و پروفایل‌ها روی دستگاه شما می‌مانند.",
  "Enabled · GitHub #{issue}": "فعال · GitHub #{issue}",
  Enabled: "فعال",
  "Upload failed. Check your token and connection. Duru VPN will retry automatically.":
    "بارگذاری ناموفق بود. توکن و اتصال‌تان را بررسی کنید. Duru VPN خودکار دوباره تلاش می‌کند.",
  "Waiting for automatic upload.": "در انتظار بارگذاری خودکار.",
  "Report up to date.": "گزارش به‌روز است.",
  "Disable and forget token": "غیرفعال کن و توکن را فراموش کن",
  "Existing public reports remain on GitHub. Revoke the token in GitHub Settings.":
    "گزارش‌های عمومی موجود روی GitHub می‌مانند. توکن را در تنظیمات GitHub باطل کنید.",
  "Use a dedicated, expiring GitHub token permitted to create and edit issues in this repository. Grant only Issues read and write if available. The token is stored unencrypted in an owner-only file on this device.":
    "از یک توکن GitHub اختصاصی و زمان‌دار استفاده کنید که اجازه ساخت و ویرایش issue در این مخزن را داشته باشد. اگر ممکن است فقط دسترسی خواندن و نوشتن Issues بدهید. توکن بدون رمزگذاری در فایلی با دسترسی فقط مالک روی این دستگاه ذخیره می‌شود.",
  "GitHub token settings": "تنظیمات توکن GitHub",
  "GitHub access token": "توکن دسترسی GitHub",
  "I agree to publish these diagnostics automatically when I open Duru VPN, change routes or encounter errors.":
    "موافقم این اطلاعات تشخیصی وقتی Duru VPN را باز می‌کنم، مسیر را عوض می‌کنم یا با خطا روبه‌رو می‌شوم، خودکار منتشر شود.",
  "Enable automatic feedback": "فعال کردن بازخورد خودکار",
  "Current snapshot": "اسنپ‌شات فعلی",
  "Up to eight recent snapshots are grouped together. Updates are limited to once every five minutes and duplicate snapshots are skipped.":
    "تا هشت اسنپ‌شات اخیر با هم گروه‌بندی می‌شوند. به‌روزرسانی‌ها حداکثر هر پنج دقیقه یک بار انجام می‌شوند و اسنپ‌شات‌های تکراری رد می‌شوند.",

  // --- service access ---
  "Service Access": "دسترسی به سرویس‌ها",
  "Connect first. This checks signed-out web access through your current proxy for Google, Gemini, YouTube, ChatGPT and Claude. Your accounts and browser cookies are never used.":
    "اول وصل شوید. این بررسی، دسترسی وبِ بدون ورود را از پروکسی فعلی شما برای Google و Gemini و YouTube و ChatGPT و Claude می‌سنجد. حساب‌ها و کوکی‌های مرورگر شما هرگز استفاده نمی‌شوند.",
  "Testing…": "در حال تست…",
  "Test current route": "تست مسیر فعلی",
  "HTTP {code}": "HTTP {code}",
  "No response": "پاسخی نیامد",
  "This exit received a refusal. Select another eligible server in Connection Mode, reconnect and test again.":
    "این خروجی رد شد. در «حالت اتصال» سرور واجد شرایط دیگری انتخاب کنید، دوباره وصل شوید و دوباره تست کنید.",
  "An HTTP 403 can come from shared exit IP reputation or region and account restrictions. Check service eligibility. A successful public page check does not guarantee account access.":
    "خطای HTTP 403 می‌تواند از اعتبار IP خروجیِ مشترک یا محدودیت‌های منطقه و حساب باشد. واجد شرایط بودن برای سرویس را بررسی کنید. موفق بودن بررسی صفحه عمومی، دسترسی به حساب را تضمین نمی‌کند.",
};
