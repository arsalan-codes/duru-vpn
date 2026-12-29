/**
 * Persian for the panel components (AppBypass, ProcessBypass,
 * PairShare, ShareApp, Privacy, Psiphon, Appearance), keyed by the
 * English source string passed to tr(). Proper names (Psiphon, Auto,
 * Duru VPN, QR, HTTP, SOCKS5…) stay Latin inside the Persian text.
 */
export const dict: Record<string, string> = {
  // AppBypass
  "Bypass selected": "عبور مستقیم انتخاب‌شده‌ها",
  "Only selected": "فقط انتخاب‌شده‌ها",
  "Not installed": "نصب نیست",
  System: "سیستمی",
  "Unable to read usage statistics.": "خواندن آمار استفاده ممکن نشد.",
  "Enter a valid Android package ID such as com.example.app.":
    "یک شناسه پکیج معتبر اندروید وارد کنید، مثل com.example.app.",
  "That package is already selected.": "این پکیج قبلاً انتخاب شده است.",
  "You can select up to {n} apps.": "حداکثر {n} برنامه می‌توانید انتخاب کنید.",
  "App Bypass": "عبور مستقیم برنامه‌ها",
  "Search apps or package IDs": "جستجوی برنامه یا شناسه پکیج",
  "Clear search": "پاک کردن جستجو",
  "Refresh installed apps": "تازه‌سازی برنامه‌های نصب‌شده",
  "Bypass Suggestions": "پیشنهادهای عبور مستقیم",
  "Based on seven days of local app usage. Only apps you select are excluded.":
    "بر اساس هفت روز استفاده محلی از برنامه‌ها. فقط برنامه‌هایی که انتخاب می‌کنید مستثنا می‌شوند.",
  "Allow usage access for Duru VPN": "اجازه دسترسی به آمار استفاده برای Duru VPN",
  "Only selected apps use the VPN. Other apps connect directly.":
    "فقط برنامه‌های انتخاب‌شده از VPN استفاده می‌کنند. بقیه مستقیم وصل می‌شوند.",
  "App filter": "فیلتر برنامه‌ها",
  "All apps": "همه برنامه‌ها",
  "Selected · {n}": "انتخاب‌شده · {n}",
  "System apps": "برنامه‌های سیستمی",
  "Installed applications": "برنامه‌های نصب‌شده",
  "Couldn’t load installed apps": "بارگذاری برنامه‌های نصب‌شده ممکن نشد",
  "Try again": "تلاش دوباره",
  "Selected ({n})": "انتخاب‌شده ({n})",
  Suggested: "پیشنهادی",
  "Available ({n})": "در دسترس ({n})",
  "No installed apps found": "برنامه نصب‌شده‌ای پیدا نشد",
  "No apps selected yet": "هنوز برنامه‌ای انتخاب نشده است",
  "No apps match your search": "برنامه‌ای با جستجوی شما مطابقت ندارد",
  "Switch to All apps and pick the apps you want to configure.":
    "به «همه برنامه‌ها» بروید و برنامه‌های موردنظرتان را انتخاب کنید.",
  "Try a different name or package ID, or add a package manually below.":
    "نام یا شناسه پکیج دیگری را امتحان کنید، یا پایین‌تر یک پکیج را دستی اضافه کنید.",
  "Select shown": "انتخاب نمایش‌داده‌شده‌ها",
  "Clear all": "پاک کردن همه",
  "Limit of {n} apps reached.": "به سقف {n} برنامه رسیده‌اید.",
  "Split-tunnel mode": "حالت تونل تقسیم‌شده",
  "Only selected apps are routed through the VPN. Every other app, including Duru VPN, uses your normal connection.":
    "فقط برنامه‌های انتخاب‌شده از VPN رد می‌شوند. هر برنامه دیگری، از جمله Duru VPN، از اتصال عادی شما استفاده می‌کند.",
  "Selected apps use your normal internet connection outside the VPN. Every other app is routed through Duru VPN.":
    "برنامه‌های انتخاب‌شده بیرون از VPN از اینترنت عادی شما استفاده می‌کنند. هر برنامه دیگری از Duru VPN رد می‌شود.",
  "Add package ID manually": "افزودن دستی شناسه پکیج",
  Add: "افزودن",
  "Use this for apps hidden from the list. Changes save automatically and restart a connected VPN.":
    "برای برنامه‌هایی که در فهرست نیستند از این استفاده کنید. تغییرات خودکار ذخیره می‌شوند و VPN متصل را ری‌استارت می‌کنند.",

  // ProcessBypass
  "Enter a process name such as firefox.exe (no path, no spaces).":
    "نام فرایند را وارد کنید، مثل firefox.exe (بدون مسیر، بدون فاصله).",
  "Enter a process name such as firefox (no path, no spaces).":
    "نام فرایند را وارد کنید، مثل firefox (بدون مسیر، بدون فاصله).",
  "That process is already bypassed.": "این فرایند قبلاً در فهرست عبور مستقیم هست.",
  "Process bypass": "عبور مستقیم فرایند",
  "Process Bypass": "عبور مستقیم فرایندها",
  "These processes connect directly, outside the Windows System Tunnel.":
    "این فرایندها مستقیم و بیرون از تونل سیستمی Windows وصل می‌شوند.",
  "Saved for the Windows System Tunnel and future Linux support; it does not change Linux routing yet.":
    "برای تونل سیستمی Windows و پشتیبانی آینده Linux ذخیره می‌شود؛ هنوز مسیریابی Linux را تغییر نمی‌دهد.",
  "Bypassed processes ({n})": "فرایندهای عبور مستقیم ({n})",
  "Remove {name} from process bypass": "حذف {name} از عبور مستقیم فرایندها",
  Remove: "حذف",
  "Add a process by name": "افزودن فرایند با نام",
  "Matching is by process name including .exe. Applies when System Tunnel is enabled; reconnect after changing it.":
    "تطبیق بر اساس نام فرایند و با احتساب .exe است. وقتی تونل سیستمی فعال باشد اعمال می‌شود؛ بعد از تغییر، دوباره وصل شوید.",
  "Matching is by process name. Applies when System Tunnel is enabled; reconnect after changing it.":
    "تطبیق بر اساس نام فرایند است. وقتی تونل سیستمی فعال باشد اعمال می‌شود؛ بعد از تغییر، دوباره وصل شوید.",
  "Running processes": "فرایندهای در حال اجرا",
  "Search running processes": "جستجوی فرایندهای در حال اجرا",
  "Loading running processes…": "در حال بارگذاری فرایندهای در حال اجرا…",
  "Could not list running processes ({error}). Add a name manually above.":
    "فهرست فرایندهای در حال اجرا گرفته نشد ({error}). بالا یک نام را دستی اضافه کنید.",
  "No running processes match.": "فرایند در حال اجرایی مطابقت ندارد.",
  "Bypass {name}": "عبور مستقیم {name}",
  "Showing the first 80 matches; search to narrow the list.":
    "۸۰ نتیجه اول نمایش داده می‌شود؛ برای محدود کردن فهرست جستجو کنید.",

  // PairShare
  "Pair & Share is off": "جفت‌سازی و اشتراک خاموش است",
  "Pair & Share needs attention": "جفت‌سازی و اشتراک نیاز به توجه دارد",
  "Sharing is active": "اشتراک‌گذاری فعال است",
  "Starting Pair & Share…": "در حال شروع جفت‌سازی و اشتراک…",
  "Waiting for a VPN connection": "در انتظار اتصال VPN",
  "Turn it on to share this device's VPN connection with nearby devices.":
    "روشنش کنید تا اتصال VPN این دستگاه را با دستگاه‌های نزدیک به اشتراک بگذارید.",
  "{n} active connection · HTTP & SOCKS5 on port {port}":
    "{n} اتصال فعال · HTTP و SOCKS5 روی پورت {port}",
  "{n} active connections · HTTP & SOCKS5 on port {port}":
    "{n} اتصال فعال · HTTP و SOCKS5 روی پورت {port}",
  "The local proxy opens as soon as the tunnel is ready.":
    "پروکسی محلی به‌محض آماده شدن تونل باز می‌شود.",
  "Pairing values are ready. Sharing starts when you connect.":
    "مقادیر جفت‌سازی آماده‌اند. اشتراک‌گذاری هنگام اتصال شروع می‌شود.",
  "Pair & Share": "جفت‌سازی و اشتراک",
  "Share this device's VPN connection as a local proxy on the same Wi-Fi or hotspot.":
    "اتصال VPN این دستگاه را به‌صورت پروکسی محلی روی همان Wi-Fi یا هات‌اسپات به اشتراک بگذارید.",
  "Share local proxy": "اشتراک‌گذاری پروکسی محلی",
  "Nearby devices use one address, port and pairing code. No extra app is needed.":
    "دستگاه‌های نزدیک از یک آدرس، پورت و کد جفت‌سازی استفاده می‌کنند. برنامه اضافه‌ای لازم نیست.",
  "Works over Wi-Fi, a hotspot or USB tethering.":
    "روی Wi-Fi، هات‌اسپات یا اشتراک اینترنت USB کار می‌کند.",
  "One port speaks both HTTP and SOCKS5.":
    "یک پورت هم HTTP و هم SOCKS5 را پشتیبانی می‌کند.",
  "Pairing code required. Local destinations are blocked.":
    "کد جفت‌سازی لازم است. مقصدهای محلی بسته‌اند.",
  "Pair & Share QR code": "کد QR جفت‌سازی و اشتراک",
  "QR proxy link": "لینک پروکسی QR",
  "No network address": "آدرس شبکه‌ای نیست",
  "Proxy address": "آدرس پروکسی",
  "Copy proxy address": "کپی آدرس پروکسی",
  Protocol: "پروتکل",
  Username: "نام کاربری",
  "Copy username": "کپی نام کاربری",
  "Pairing code": "کد جفت‌سازی",
  "Copy pairing code": "کپی کد جفت‌سازی",
  "Share on": "اشتراک روی",
  "Share network address": "آدرس شبکه اشتراک‌گذاری",
  "No Wi-Fi, Ethernet or hotspot address is available. Connect this device to a local network first.":
    "آدرس Wi-Fi، اترنت یا هات‌اسپاتی در دسترس نیست. اول این دستگاه را به یک شبکه محلی وصل کنید.",
  "HTTP link": "لینک HTTP",
  "Copy HTTP proxy link": "کپی لینک پروکسی HTTP",
  "SOCKS5 link": "لینک SOCKS5",
  "Copy SOCKS5 proxy link": "کپی لینک پروکسی SOCKS5",
  "Proxy port": "پورت پروکسی",
  "Enter a port between 1024 and 65535.": "پورتی بین 1024 تا 65535 وارد کنید.",
  "One port serves both HTTP and SOCKS5. Changing it does not restart the VPN.":
    "یک پورت هر دو HTTP و SOCKS5 را ارائه می‌دهد. تغییرش VPN را ری‌استارت نمی‌کند.",
  "New pairing code": "کد جفت‌سازی جدید",
  "Rotating revokes access for devices using the old code.":
    "تعویض کد، دسترسی دستگاه‌هایی را که از کد قبلی استفاده می‌کنند قطع می‌کند.",
  "On the other device, open the Wi-Fi or app proxy settings, choose HTTP or SOCKS5 and enter the values above.":
    "در دستگاه دیگر، تنظیمات پروکسی Wi-Fi یا برنامه را باز کنید، HTTP یا SOCKS5 را انتخاب کنید و مقادیر بالا را وارد کنید.",
  "The proxy protocol is not encrypted between devices. Use Pair & Share only on a Wi-Fi or hotspot you trust.":
    "پروتکل پروکسی بین دستگاه‌ها رمزنگاری نشده است. جفت‌سازی و اشتراک را فقط روی Wi-Fi یا هات‌اسپاتی که به آن اعتماد دارید استفاده کنید.",
  "Shared traffic uses the active VPN route and stops when the VPN disconnects. Local and private destinations are blocked.":
    "ترافیک اشتراکی از مسیر فعال VPN استفاده می‌کند و با قطع VPN متوقف می‌شود. مقصدهای محلی و خصوصی بسته‌اند.",
  "Anyone with the QR code or pairing code can use your VPN while sharing is on.":
    "هر کسی که کد QR یا کد جفت‌سازی را داشته باشد، تا وقتی اشتراک‌گذاری روشن است می‌تواند از VPN شما استفاده کند.",
  "If Windows Firewall asks, allow Duru VPN on private networks so nearby devices can reach the proxy. If they still cannot connect, check that the network is set to Private, not Public.":
    "اگر Windows Firewall پرسید، Duru VPN را روی شبکه‌های خصوصی مجاز کنید تا دستگاه‌های نزدیک به پروکسی برسند. اگر باز هم وصل نشدند، بررسی کنید شبکه روی Private باشد، نه Public.",

  // ShareApp
  "Download the latest Duru VPN for your phone:":
    "آخرین نسخه Duru VPN را برای گوشی‌تان دانلود کنید:",
  "Share sheet unavailable here, so the link was copied instead.":
    "پنجره اشتراک‌گذاری اینجا در دسترس نیست، پس لینک به‌جایش کپی شد.",
  "Could not share or copy here; use the copy button next to the link.":
    "اینجا اشتراک‌گذاری یا کپی ممکن نشد؛ از دکمه کپی کنار لینک استفاده کنید.",
  "Share Duru VPN": "اشتراک‌گذاری Duru VPN",
  "Let a friend scan this code to download the latest version for their own phone. The page picks the right APK for their device architecture, so the code stays correct for every future release.":
    "بگذارید دوستتان این کد را اسکن کند تا آخرین نسخه را برای گوشی خودش دانلود کند. صفحه APK مناسب معماری دستگاه او را انتخاب می‌کند، پس کد برای همه نسخه‌های آینده هم درست می‌ماند.",
  "QR code linking to {url}": "کد QR با لینک {url}",
  "Scan to download Duru VPN": "برای دانلود Duru VPN اسکن کنید",
  "Latest release, matched to the scanning phone":
    "آخرین نسخه، متناسب با گوشی اسکن‌کننده",
  "Latest release, matched to the scanning phone · you run {version}":
    "آخرین نسخه، متناسب با گوشی اسکن‌کننده · نسخه شما {version} است",
  "The QR code could not be generated here; share the link below instead.":
    "کد QR اینجا ساخته نشد؛ به‌جایش لینک پایین را به اشتراک بگذارید.",
  "Copy download link": "کپی لینک دانلود",
  "Share link": "اشتراک‌گذاری لینک",
  "Latest release on GitHub": "آخرین نسخه در GitHub",
  "The code contains only the public download link — no account, no settings, nothing about you.":
    "کد فقط لینک عمومی دانلود را دارد — نه حساب کاربری، نه تنظیمات، نه چیزی درباره شما.",
  "Downloads come straight from the official GitHub release, with sizes and SHA256 checksums shown on the page.":
    "دانلودها مستقیم از نسخه رسمی GitHub می‌آیند و حجم و چک‌سام SHA256 آن‌ها در صفحه نشان داده می‌شود.",
  "Android will warn about installing an app from outside the Play Store and ask your friend to allow installs from their browser. That is expected for a direct APK; they can turn the permission back off afterwards.":
    "اندروید درباره نصب برنامه از بیرون Play Store هشدار می‌دهد و از دوستتان می‌خواهد نصب از مرورگر را مجاز کند. برای APK مستقیم این طبیعی است؛ بعداً می‌تواند این مجوز را دوباره خاموش کند.",

  // Privacy
  "On (Recommended)": "روشن (پیشنهادی)",
  On: "روشن",
  Off: "خاموش",
  Bypass: "عبور مستقیم",
  "Direct connections can reveal your IP. Only exclude services you trust.":
    "اتصال‌های مستقیم می‌توانند IP شما را آشکار کنند. فقط سرویس‌هایی را مستثنا کنید که به آن‌ها اعتماد دارید.",
  "All split routes are off. Your selection is saved for later.":
    "همه مسیرهای تقسیم‌شده خاموش‌اند. انتخاب شما برای بعد ذخیره شده است.",
  "Auto (Recommended)": "Auto (پیشنهادی)",
  Custom: "سفارشی",
  "Use a DNS server by IP address": "استفاده از سرور DNS با آدرس IP",
  "DNS server IPv4 address": "آدرس IPv4 سرور DNS",
  "e.g. 1.0.0.1": "مثلاً 1.0.0.1",
  "Enter a valid IPv4 address. {name} remains selected.":
    "یک آدرس IPv4 معتبر وارد کنید. {name} انتخاب‌شده می‌ماند.",
  // Resolver details (privacy.ts), kill-switch labels (uiux.ts) and
  // theme labels (theme.ts) arrive as values and are wrapped with
  // tr(value) at display time; their entries belong with those files.
  "A selected resolver receives standard DNS queries over TCP through the tunnel. It must accept TCP on port 53. If it is unreachable, choose Auto.":
    "حل‌کننده انتخاب‌شده پرس‌وجوهای استاندارد DNS را روی TCP و از داخل تونل دریافت می‌کند. باید TCP روی پورت 53 را بپذیرد. اگر در دسترس نبود، Auto را انتخاب کنید.",
  "Private DNS and apps with built-in encrypted DNS may use a different resolver.":
    "DNS خصوصی و برنامه‌های دارای DNS رمزنگاری‌شده داخلی ممکن است از حل‌کننده دیگری استفاده کنند.",
  "Your configuration specifies direct DNS. Choose Auto to keep name resolution inside the route.":
    "پیکربندی شما DNS مستقیم را مشخص کرده است. برای ماندن حل نام‌ها داخل مسیر، Auto را انتخاب کنید.",
  "Block connections without VPN": "بستن اتصال‌ها بدون VPN",
  "Open Android VPN settings": "باز کردن تنظیمات VPN اندروید",
  "Open the gear next to Duru VPN. Enable Always-on VPN, then Block connections without VPN. To turn the kill switch off, disable blocking there.":
    "چرخ‌دنده کنار Duru VPN را باز کنید. Always-on VPN را فعال کنید، بعد Block connections without VPN را. برای خاموش کردن Kill Switch، بستن اتصال‌ها را همان‌جا غیرفعال کنید.",
  "Android enforces this even if Duru VPN stops. Internet access may stay blocked until you connect manually, including after a reboot. Bypassed apps may also lose access.":
    "اندروید این را حتی اگر Duru VPN متوقف شود اعمال می‌کند. دسترسی به اینترنت ممکن است تا وقتی دستی وصل شوید بسته بماند، حتی بعد از ری‌استارت. برنامه‌های دارای عبور مستقیم هم ممکن است دسترسی را از دست بدهند.",
  "Connect on Android 10 or later to verify the system setting here. On older versions, check Android settings.":
    "برای بررسی تنظیم سیستمی در اینجا، روی اندروید ۱۰ یا بالاتر وصل شوید. در نسخه‌های قدیمی‌تر، تنظیمات اندروید را بررسی کنید.",
  "Show the next available graph every 20 seconds while connected. Rotation pauses when you inspect a sample, open Bypass or leave the dashboard.":
    "هنگام اتصال، هر ۲۰ ثانیه نمودار در دسترس بعدی را نشان بده. وقتی نمونه‌ای را بررسی می‌کنید، عبور مستقیم را باز می‌کنید یا از داشبورد بیرون می‌روید، چرخش متوقف می‌شود.",
  "Latency uses an HTTPS check through the tunnel. Loss appears after you run a UDP test.":
    "تأخیر با یک بررسی HTTPS از داخل تونل سنجیده می‌شود. اتلاف بعد از اجرای تست UDP نمایش داده می‌شود.",
  "Enable System Tunnel to apply these settings. Local proxy mode only covers apps that use the proxy.":
    "برای اعمال این تنظیمات تونل سیستمی را فعال کنید. حالت پروکسی محلی فقط برنامه‌هایی را پوشش می‌دهد که از پروکسی استفاده می‌کنند.",
  "Keep IPv4 and IPv6 inside the VPN and prevent apps from explicitly switching to a physical network. Off lets apps request a direct network.":
    "IPv4 و IPv6 را داخل VPN نگه دارید و نگذارید برنامه‌ها صریحاً به شبکه فیزیکی سوییچ کنند. خاموش بودنش به برنامه‌ها اجازه می‌دهد شبکه مستقیم درخواست کنند.",
  "Block DNS and IPv6 packets that escape the System Tunnel. Turning this off keeps the standard routing rules.":
    "بسته‌های DNS و IPv6 را که از تونل سیستمی بیرون می‌روند ببندید. خاموش کردن این گزینه قواعد استاندارد مسیریابی را نگه می‌دارد.",
  "Explicit bypass rules still apply. Use Internet Kill Switch for additional protection.":
    "قواعد صریح عبور مستقیم همچنان اعمال می‌شوند. برای محافظت بیشتر از Kill Switch اینترنت استفاده کنید.",
  "Current tunnel protection is on. Changes take effect on reconnect.":
    "محافظت فعلی تونل روشن است. تغییرات هنگام اتصال دوباره اعمال می‌شوند.",
  "Current tunnel protection is off. Changes take effect on reconnect.":
    "محافظت فعلی تونل خاموش است. تغییرات هنگام اتصال دوباره اعمال می‌شوند.",
  "Block traffic outside the Windows System Tunnel while it is up, including during route failures. Engine traffic, DHCP and configured bypass ranges and processes remain allowed. Disconnect removes the rules. System Tunnel requires administrator.":
    "تا وقتی تونل سیستمی Windows برقرار است، ترافیک بیرون از آن را ببندید، از جمله هنگام خرابی مسیر. ترافیک موتور، DHCP و بازه‌ها و فرایندهای عبور مستقیمِ تنظیم‌شده همچنان مجازند. قطع اتصال قواعد را حذف می‌کند. تونل سیستمی به دسترسی مدیر سیستم نیاز دارد.",
  "Block traffic outside the System Tunnel with nftables while its rules are installed, including during route failures. Engine traffic, DHCP and configured exclusions remain allowed. Disconnect removes the rules.":
    "تا وقتی قواعد nftables نصب‌اند، ترافیک بیرون از تونل سیستمی را با nftables ببندید، از جمله هنگام خرابی مسیر. ترافیک موتور، DHCP و استثناهای تنظیم‌شده همچنان مجازند. قطع اتصال قواعد را حذف می‌کند.",
  "Search services": "جستجوی سرویس‌ها",
  "Search services or domains": "جستجوی سرویس یا دامنه",
  "Selected domains and subdomains use direct DNS and web connections on TCP ports 80 and 443. This can reveal your IP. Shared IPs, QUIC and names hidden by encrypted DNS stay on the VPN.":
    "دامنه‌ها و زیردامنه‌های انتخاب‌شده از DNS مستقیم و اتصال وب روی پورت‌های TCP 80 و 443 استفاده می‌کنند. این می‌تواند IP شما را آشکار کند. IPهای اشتراکی، QUIC و نام‌های پنهان‌شده با DNS رمزنگاری‌شده روی VPN می‌مانند.",
  "Requires Android 10+, Auto DNS, Bypass selected mode and Android blocking off. Reconnect after changing Android blocking.":
    "به اندروید ۱۰ به بالا، DNS روی Auto، حالت «عبور مستقیم انتخاب‌شده‌ها» و خاموش بودن بستن اتصال در اندروید نیاز دارد. بعد از تغییر بستن اتصال اندروید، دوباره وصل شوید.",
  "Service bypass is inactive. Requires Android 10+, Auto DNS, Bypass selected mode and Android blocking off. Reconnect after changing Android blocking.":
    "عبور مستقیم سرویس‌ها غیرفعال است. به اندروید ۱۰ به بالا، DNS روی Auto، حالت «عبور مستقیم انتخاب‌شده‌ها» و خاموش بودن بستن اتصال در اندروید نیاز دارد. بعد از تغییر بستن اتصال اندروید، دوباره وصل شوید.",
  "No matching services": "سرویس مطابقتی نیست",

  // Psiphon
  "Psiphon settings": "تنظیمات Psiphon",
  Country: "کشور",
  Normal: "عادی",
  "CDN fronting": "فرانتینگ CDN",
  "CDN transport": "انتقال CDN",
  "All available": "همه در دسترس‌ها",
  "Aggressive mode": "حالت تهاجمی",
  "Auto uses provider defaults. Region availability varies. Aggressive mode starts more parallel attempts and may use more battery.":
    "Auto از پیش‌فرض‌های ارائه‌دهنده استفاده می‌کند. در دسترس بودن منطقه‌ها متفاوت است. حالت تهاجمی تلاش‌های موازی بیشتری شروع می‌کند و ممکن است باتری بیشتری مصرف کند.",
  "Requires a provider with Conduit broker support. If unavailable, choose Auto or import a compatible profile.":
    "به ارائه‌دهنده‌ای با پشتیبانی از واسط Conduit نیاز دارد. اگر در دسترس نبود، Auto را انتخاب کنید یا پروفایل سازگاری وارد کنید.",
  "Requires compatible fronted servers. QUIC also requires UDP.":
    "به سرورهای فرانتینگ سازگار نیاز دارد. QUIC به UDP هم نیاز دارد.",

  // Lantern
  "Lantern settings": "تنظیمات Lantern",
  Location: "لوکیشن",
  "Lantern location": "لوکیشن Lantern",
  "Smart Location (automatic)": "Smart Location (خودکار)",
  "not currently offered": "فعلاً ارائه نمی‌شود",
  "Connect with Lantern once and the countries it offers this account will appear here.":
    "یک بار با Lantern وصل شوید تا کشورهایی که به این حساب ارائه می‌کند اینجا بیایند.",
  "Lantern is not offering the selected country right now, so the connection uses Smart Location instead.":
    "Lantern فعلاً کشور انتخاب‌شده را ارائه نمی‌کند، پس اتصال به‌جای آن از Smart Location استفاده می‌کند.",
  "Lantern decides which countries each account can use; on a free account the list is smaller and server selection is officially a Pro feature, so a chosen country is never guaranteed. If it is unavailable, Duru falls back to Smart Location and says so in the log.":
    "Lantern تعیین می‌کند هر حساب به کدام کشورها دسترسی دارد؛ در حساب رایگان فهرست کوچک‌تر است و انتخاب سرور رسماً قابلیت Pro است، پس کشور انتخاب‌شده هیچ‌وقت تضمینی نیست. اگر در دسترس نباشد، Duru به Smart Location برمی‌گردد و در لاگ می‌گوید.",
  "Changing the location reconnects Lantern with the new choice.":
    "تغییر لوکیشن، Lantern را با انتخاب تازه دوباره وصل می‌کند.",

  // Appearance
  "Speedify Light": "Speedify روشن",
  "Crisp white cards, soft ice-blue surfaces and azure accents.":
    "کارت‌های سفید شفاف، سطح‌های آبی یخی ملایم و لهجه‌های لاجوردی.",
  "Speedify Dark": "Speedify تیره",
  "Deep navy panels with glowing blue-to-cyan highlights.":
    "پنل‌های سرمه‌ای عمیق با هایلایت‌های درخشان آبی تا فیروزه‌ای.",
  "Follow system": "پیروی از سیستم",
  "Switch automatically with your device appearance.":
    "به‌طور خودکار با ظاهر دستگاه شما عوض می‌شود.",
  "Could not save your sound preference.": "ذخیره ترجیح صدای شما ممکن نشد.",
  "Theme & appearance": "تم و ظاهر",
  "Changes apply immediately on this device.":
    "تغییرات بلافاصله روی این دستگاه اعمال می‌شوند.",
  "Connection sounds": "صداهای اتصال",
  "Play a short chime on connect and disconnect.":
    "هنگام اتصال و قطع، یک صدای کوتاه پخش کن.",
  "Application theme": "تم برنامه",
  Active: "فعال",
  "Speedify palette": "پالت Speedify",
  "Following system · currently {theme}": "پیروی از سیستم · در حال حاضر {theme}",
  "{theme} theme active": "تم {theme} فعال است",
  "dashboard, settings, logs, updater and notifications follow the selected theme.":
    "داشبورد، تنظیمات، لاگ‌ها، به‌روزرسان و اعلان‌ها از تم انتخاب‌شده پیروی می‌کنند.",
  Azure: "لاجوردی",
  Cyan: "فیروزه‌ای",
  Teal: "سبزآبی",
  Navy: "سرمه‌ای",
  "Android Private DNS is set to a hostname{name}. It can override the VPN resolver and leak DNS queries; set Private DNS to Off or Automatic for full DNS protection.":
    "DNS خصوصی اندروید روی نام میزبان{name} تنظیم شده است. این گزینه می‌تواند DNS VPN را دور بزند و پرس‌وجوهای DNS را خارج از تونل ارسال کند؛ برای محافظت کامل DNS، DNS خصوصی را روی خاموش یا خودکار بگذارید.",
  "Open Private DNS settings": "باز کردن تنظیمات DNS خصوصی",
};
