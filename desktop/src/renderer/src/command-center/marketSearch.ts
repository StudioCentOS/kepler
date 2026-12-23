import type { LiveMarketplaceItem } from '../../../shared/storeCatalog';

export type MarketAnswer = { items: LiveMarketplaceItem[]; liveRegistryReachable: boolean };

/**
 * The outside registries take seconds, the catalogue of Kepler takes none: it is shown first, and the
 * full answer takes its place. A late or failed answer never takes away what is already on the page.
 */
export async function searchMarket(
  ask: (live: boolean) => Promise<MarketAnswer>,
  show: (answer: MarketAnswer) => void,
): Promise<void> {
  let complete = false;
  const own = ask(false)
    .catch((): MarketAnswer => ({ items: [], liveRegistryReachable: false }))
    .then((answer) => {
      if (!complete) show(answer);
    });
  const full = ask(true).then(
    (answer) => {
      complete = true;
      show(answer);
    },
    () => undefined,
  );
  await Promise.all([own, full]);
}
