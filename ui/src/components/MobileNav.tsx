import { Icon } from "../icons";
import type { IconName } from "../icons";
import type { Key, Lang, Translate } from "../i18n";
import type { Page } from "../types";

const items: Array<{ page: Page; icon: IconName; label: Key }> = [
  { page: "dashboard", icon: "dashboard", label: "nav.dashboard" },
  { page: "settings", icon: "settings", label: "nav.settings" },
  { page: "logs", icon: "terminal", label: "nav.logs" },
];

export function MobileNav({
  t,
  lang,
  page,
  onNavigate,
  onLang,
}: {
  t: Translate;
  lang: Lang;
  page: Page;
  onNavigate: (page: Page) => void;
  onLang: (lang: Lang) => void;
}) {
  return (
    <nav className="mobile-nav" aria-label={t("nav.section")}>
      {items.map((item) => (
        <button
          key={item.page}
          type="button"
          className="mobile-nav-item"
          data-active={page === item.page}
          aria-current={page === item.page ? "page" : undefined}
          title={t(item.label)}
          onClick={() => onNavigate(item.page)}
        >
          <span className="mobile-nav-icon">
            <Icon name={item.icon} size={20} />
          </span>
          <span className="mobile-nav-label">{t(item.label)}</span>
        </button>
      ))}
      <button
        type="button"
        className="mobile-nav-item mobile-nav-lang"
        title={lang === "fa" ? "English" : "فارسی"}
        onClick={() => onLang(lang === "fa" ? "en" : "fa")}
        aria-label={lang === "fa" ? "English" : "فارسی"}
      >
        <span className="mobile-nav-icon">
          <Icon name="globe" size={20} />
        </span>
        <span className="mobile-nav-label">{lang === "fa" ? "EN" : "فا"}</span>
      </button>
    </nav>
  );
}
