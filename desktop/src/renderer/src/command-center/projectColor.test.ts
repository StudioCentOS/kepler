import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';
import type { Project } from '../../../shared/commandCenter';
import { projectColor } from './projectColor';

const projects = Array.from({ length: 9 }, (_, i) => ({ id: `p${i}`, createdAt: `2026-01-0${i + 1}` })) as Project[];

it('keeps the colour of a project by its place, and starts over after eight', () => {
  expect(projectColor(projects, 'p0')).toBe('var(--kp-project-1, #cba6f7)');
  expect(projectColor(projects, 'p8')).toBe(projectColor(projects, 'p0'));
  expect(projectColor(projects, 'gone')).toBe('var(--cc-text-3)');
});

it('has a colour of the light theme for each of them', () => {
  const css = readFileSync(new URL('./commandCenter.css', import.meta.url), 'utf8');
  const latte = css.slice(css.indexOf("[data-cc-theme='catppuccin-latte'] {"));
  const block = latte.slice(0, latte.indexOf('}'));
  for (let i = 1; i <= 8; i += 1) expect(block).toMatch(new RegExp(`--kp-project-${i}: #[0-9a-f]{6};`));
});
