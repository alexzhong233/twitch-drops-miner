// Preserve Twitch's hue, adjusting only colors that fail normal-text contrast
// against the darkest-to-lightest surfaces used by the profile controls (#333).
export function readableNameColor(
  color: string | null,
  theme: 'dark' | 'light' = 'dark',
): string | undefined {
  if (!color || !/^#[\da-f]{6}$/i.test(color)) return undefined;
  const rgb = [1, 3, 5].map((offset) => parseInt(color.slice(offset, offset + 2), 16));
  const linear = (value: number) => {
    const channel = value / 255;
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  };
  const luminance = (channels: number[]) =>
    channels.reduce(
      (total, channel, index) => total + linear(channel) * ([0.2126, 0.7152, 0.0722][index] ?? 0),
      0,
    );
  // Light surfaces use #e4e4e7, matching readableNameColor's light palette.
  const background = theme === 'light' ? luminance([0xe4, 0xe4, 0xe7]) : linear(51);
  const contrast = (value: number) =>
    (Math.max(value, background) + 0.05) / (Math.min(value, background) + 0.05);
  for (let step = 0; step <= 100; step++) {
    const adjusted =
      theme === 'light'
        ? rgb.map((channel) => Math.round(channel * (1 - step / 100)))
        : rgb.map((channel) => Math.round(channel + ((255 - channel) * step) / 100));
    if (contrast(luminance(adjusted)) >= 4.5)
      return `#${adjusted.map((channel) => channel.toString(16).padStart(2, '0')).join('')}`;
  }
  return undefined;
}
