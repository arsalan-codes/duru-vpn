"use strict";
const repo = "arsalan-codes/duru-vpn";
const releases = "https://github.com/" + repo + "/releases/";
const byId = id => document.getElementById(id);
const buttons = document.querySelectorAll("[data-os]");
const labels = {windows:"ویندوز", android:"اندروید", linux:"لینوکس"};
const groups = {windows:[], android:[], linux:[]};
const ua = navigator.userAgent;
const detected = /android/i.test(ua) ? "android" : /windows/i.test(ua) ? "windows" :
  /linux/i.test(ua) ? "linux" : null;
let selected = detected || "android";
let loaded = false;
function element(type, cls, text, href) {
  const node = document.createElement(type);
  node.className = cls;
  node.textContent = text;
  if (href) node.href = href;
  return node;
}
function show(os) {
  selected = os;
  buttons.forEach(b => b.setAttribute("aria-pressed", String(b.dataset.os === os)));
  if (!loaded) return;
  const list = byId("list");
  list.replaceChildren();
  for (const {file, title, type, hash} of groups[os]) {
    const row = element("div","row","");
    const info = element("div","description",title);
    info.append(element("bdi","",file.name+" · "+DuruArch.formatBytes(file.size)));
    row.append(element("span","type",type),info);
    if (hash) row.append(element("a","hash","SHA256 ↗",hash.browser_download_url));
    const link = element("a","get","دانلود",file.browser_download_url);
    link.setAttribute("aria-label","دانلود "+title);
    row.append(link);
    list.append(row);
  }
  if (!list.childElementCount) {
    list.append(element("a","","فایل این سیستم‌عامل در دسترس نیست. بررسی در گیت‌هاب ↗",releases+"latest"));
  }
}
buttons.forEach(b => b.onclick = () => show(b.dataset.os));
show(selected);

async function load(url, timeout) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeout);
  try {
    const res = await fetch(url, {signal: controller.signal, credentials:"omit"});
    if (!res.ok) throw Error();
    const data = await res.json();
    if (!/^v[\d.]+-\d+$/.test(data.tag_name) || !Array.isArray(data.assets)) throw Error();
    return data;
  } finally { clearTimeout(timer); }
}
async function start() {
  let snapshot = false;
  const hints = navigator.userAgentData?.getHighEntropyValues?.(["architecture","bitness"]).catch(()=>null);
  const release = await load("https://api.github.com/repos/"+repo+"/releases/latest", 4500).catch(()=>{
    snapshot = true;
    return load("./release.json", 2500);
  });
  const guess = DuruArch.detectApkArch(ua, await hints);
  const tag = release.tag_name;
  const files = release.assets.filter(f => /^[\w.+-]+$/.test(f.name) &&
    f.browser_download_url === releases+"download/"+tag+"/"+f.name);
  const find = name => files.find(f => f.name === name);
  function add(os, file, title, type) {
    if (!file) return;
    const hash = os === "windows" ? find(file.name+".sha256") : find("SHA256SUMS");
    groups[os].push({file,title,type,hash});
  }
  const match = pattern => files.find(f => pattern.test(f.name));
  add("windows",match(/-Setup\.exe$/i),"نصاب ویندوز ۶۴ بیتی","EXE");
  add("windows",match(/windows-x64\.zip$/i),"نسخهٔ قابل حمل","ZIP");
  add("linux",match(/\.deb$/),"اوبونتو و دبیان","DEB");
  add("linux",match(/\.rpm$/),"فدورا و ردهت","RPM");
  add("linux",match(/\.pkg\.tar\.zst$/),"آرچ لینوکس","ZST");
  const names = {"arm64-v8a":"اندروید ARM ۶۴ بیتی","armeabi-v7a":"اندروید ARM ۳۲ بیتی",
    "x86_64":"اندروید x86_64",universal:"نسخهٔ جامع اندروید"};
  const preferred = detected === "android" && guess.confidence === "high" ? guess.arch : "universal";
  for (const arch of new Set([preferred,"universal",...DuruArch.APK_ARCHES])) {
    add("android",files.find(f => DuruArch.assetArch(f.name) === arch),names[arch],"APK");
  }
  loaded = true;
  show(selected);
  byId("version").textContent = (snapshot ? "نسخهٔ ثبت‌شده " : "آخرین انتشار ") + tag;
  if (snapshot) byId("source").append(element("a","","نمایش اطلاعات ذخیره‌شده هنگام انتشار سایت · بررسی آخرین نسخه ↗", releases+"latest"));
  const recommended = groups[detected]?.[0];
  const direct = recommended && (detected === "windows" || (detected === "android" &&
    [preferred,"universal"].includes(DuruArch.assetArch(recommended.file.name))));
  const cta = byId("download");
  cta.href = direct ? recommended.file.browser_download_url : "#files";
  cta.textContent = direct ? "دانلود برای "+labels[detected] : "انتخاب فایل دانلود";
  if (direct) byId("detail").textContent = recommended.title+" · "+DuruArch.formatBytes(recommended.file.size);
  else document.querySelector(".other").hidden = true;
}
start().catch(()=>{
  byId("source").textContent = "دریافت فهرست ممکن نشد. لینک مستقیم گیت‌هاب در دسترس است.";
  buttons.forEach(b => b.disabled = true);
});
