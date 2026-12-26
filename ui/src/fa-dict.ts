import { dict as helpers } from "./fa-parts/helpers.ts";
import { dict as settings } from "./fa-parts/settings.ts";
import { dict as services } from "./fa-parts/services.ts";
import { dict as panels } from "./fa-parts/panels.ts";
import { dict as misc } from "./fa-parts/misc.ts";

/**
 * Persian translations keyed by the English source string, for copy
 * that lives inline in components. `tr()` in i18n.ts looks strings up
 * here; tests/i18n.test.mjs fails if a wrapped string has no entry.
 */
export const faSource: Record<string, string> = {
  ...helpers,
  ...settings,
  ...services,
  ...panels,
  ...misc,
};
