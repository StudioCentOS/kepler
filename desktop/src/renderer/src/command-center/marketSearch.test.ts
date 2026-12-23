import { expect, it } from 'vitest';
import { searchMarket, type MarketAnswer } from './marketSearch';

const answer = (name: string, live: boolean): MarketAnswer => ({ items: [{ name }] as MarketAnswer['items'], liveRegistryReachable: live });
const later = <T,>(ms: number, value: T): Promise<T> => new Promise((done) => setTimeout(() => done(value), ms));

async function shown(own: Promise<MarketAnswer>, full: Promise<MarketAnswer>): Promise<string[]> {
  const names: string[] = [];
  await searchMarket((live) => (live ? full : own), (got) => names.push(got.items[0]?.name ?? 'nothing'));
  return names;
}

it('shows what Kepler has before the registries answer', async () => {
  expect(await shown(later(1, answer('own', false)), later(20, answer('all', true)))).toEqual(['own', 'all']);
});

it('never puts the short list over the full one', async () => {
  expect(await shown(later(20, answer('own', false)), later(1, answer('all', true)))).toEqual(['all']);
});

it('keeps what Kepler has when the registries fail', async () => {
  expect(await shown(later(1, answer('own', false)), Promise.reject(new Error('down')))).toEqual(['own']);
});
