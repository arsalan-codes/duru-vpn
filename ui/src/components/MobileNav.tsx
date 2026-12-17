import { Icon } from "../icons";
import type { IconName } from "../icons";
import type { Key, Translate } from "../i18n";
import type { Page } from "../types";

const items: Array<{ page: Page; icon: IconName; label: Key }> = [
  { page: "dashboard", icon: "dashboard", label: "nav.dashboard" },
  { page: "settings", icon: "settings", label: "nav.settings" },
  { page: "logs", icon: "terminal", label: "nav.logs" },
];

export function MobileNav({
  t,
  page,
  onNavigate,
}: {
  t: Translate;
  page: Page;
  onNavigate: (page: Page) => void;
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
    </nav>
  );
}
