// Kepler's own plugins that bring a page. Each takes a line of the sidebar only while it is installed
// and on; the server holds the same rule for its routes (`plugins.rs`).
import { Cloud, Globe, type LucideIcon } from 'lucide-react';
import type { InstalledPlugin } from '../../../shared/storeCatalog';

export interface PluginPage {
  slug: string;
  view: 'cloud' | 'browser';
  label: string;
  title: string;
  icon: LucideIcon;
}

export const CLOUD_PLUGIN = 'kepler-cloud';
export const BROWSER_PLUGIN = 'kepler-browser';

const PAGES: readonly PluginPage[] = [
  { slug: CLOUD_PLUGIN, view: 'cloud', label: 'Cloud', title: 'Cloud: machines, GPUs and what they cost', icon: Cloud },
  { slug: BROWSER_PLUGIN, view: 'browser', label: 'Browser', title: 'Browser: the sites agents may open, and how far they go', icon: Globe },
];

type Installed = Pick<InstalledPlugin, 'slug' | 'enabled'>;

export const isPluginOn = (plugins: readonly Installed[], slug: string): boolean =>
  plugins.some((plugin) => plugin.slug === slug && plugin.enabled);

export const pluginPages = (plugins: readonly Installed[]): PluginPage[] =>
  PAGES.filter((page) => isPluginOn(plugins, page.slug));
