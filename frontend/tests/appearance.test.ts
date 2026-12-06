import { afterEach, expect, it, vi } from 'vitest';
import { readableNameColor } from '../src/features/account/profile';
import { initAppearanceFromStorage } from '../src/shared/lib/appearance';
import { nativeRequest } from '../src/shared/lib/desktop';

afterEach(() => vi.unstubAllGlobals());

type Theme = 'dark' | 'light';
const themes: Theme[] = ['dark', 'light'];
const isHex = (value: string | undefined) => !!value && /^#[\da-f]{6}$/i.test(value);

function luminance(color: string) {
  const channel = (index: number) => parseInt(color.slice(1 + index * 2, 3 + index * 2), 16) / 255;
  const linear = (value: number) =>
    value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  const [red, green, blue] = [channel(0), channel(1), channel(2)].map(linear);
  return 0.2126 * red! + 0.7152 * green! + 0.0722 * blue!;
}
function contrast(first: string, second: string) {
  const a = luminance(first);
  const b = luminance(second);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

function stubStorage(getItem: (key: string) => string | null) {
  vi.stubGlobal('localStorage', { getItem: vi.fn(getItem) });
}

it('lightens Twitch name colors for the dark theme surface', () => {
  const color = readableNameColor('#008000', 'dark');
  expect(isHex(color)).toBe(true);
  expect(luminance(color!)).toBeGreaterThan(luminance('#008000'));
  expect(contrast(color!, '#333333')).toBeGreaterThanOrEqual(4.5);
});

it('darkens Twitch name colors for the light theme surface', () => {
  const color = readableNameColor('#00ff00', 'light');
  expect(isHex(color)).toBe(true);
  expect(luminance(color!)).toBeLessThan(luminance('#00ff00'));
  expect(contrast(color!, '#ffffff')).toBeGreaterThanOrEqual(4);
});

it('rejects malformed name colors in both themes', () => {
  for (const theme of themes) {
    for (const color of [null, '', 'red', '#123', 'url(evil)', '#gggggg'])
      expect(readableNameColor(color, theme)).toBeUndefined();
  }
});

it('reads the saved theme from tdm.theme', () => {
  for (const theme of ['dark', 'light', 'system']) {
    const getItem = vi.fn((key: string) => (key === 'tdm.theme' ? theme : null));
    stubStorage(getItem);
    expect(initAppearanceFromStorage()).toBe(theme);
    expect(getItem).toHaveBeenCalledWith('tdm.theme');
  }
});

it('defaults to a valid theme when storage is missing, invalid or blocked', () => {
  for (const stored of [null, '', 'neon', 'url(evil)']) {
    stubStorage(() => stored);
    expect(() => initAppearanceFromStorage()).not.toThrow();
    expect(['dark', 'light', 'system']).toContain(initAppearanceFromStorage());
  }
  stubStorage(() => {
    throw new Error('storage blocked');
  });
  expect(() => initAppearanceFromStorage()).not.toThrow();
  expect(['dark', 'light', 'system']).toContain(initAppearanceFromStorage());
});

it('maps appearance reads and writes to native request kinds', () => {
  const read = nativeRequest('/api/appearance', undefined, 'GET');
  expect(read.kind.toLowerCase()).toContain('appearance');
  expect(read).not.toHaveProperty('account');

  const appearance = { theme: 'light', opacity: 0.5, blur: 8, fit: 'cover' };
  const saved = nativeRequest('/api/appearance', appearance, 'POST');
  expect(saved.kind.toLowerCase()).toContain('appearance');
  expect(saved.value).toEqual(appearance);
  expect(() => nativeRequest('/api/appearance', undefined, 'PATCH')).toThrow();
});

it('maps background upload and removal to native request kinds', () => {
  const background = { data: 'data:image/png;base64,AAAA' };
  const uploaded = nativeRequest('/api/appearance/background', background, 'POST');
  expect(uploaded.kind.toLowerCase()).toContain('background');
  expect(uploaded.value).toEqual(background);

  const removed = nativeRequest('/api/appearance/background', undefined, 'DELETE');
  expect(removed.kind.toLowerCase()).toContain('background');
  expect(() => nativeRequest('/api/appearance/background', undefined, 'PATCH')).toThrow();
});
