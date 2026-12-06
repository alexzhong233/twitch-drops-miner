import { isDesktop } from './platform';
export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}
async function parseResponse<T>(response: Response): Promise<T> {
  if (!response.ok) {
    const body: unknown = await response.json().catch(() => null);
    const detail =
      body && typeof body === 'object' && 'detail' in body && typeof body.detail === 'string'
        ? body.detail
        : 'request_failed';
    if (response.status === 401 && detail === 'authentication_required')
      window.dispatchEvent(new Event('auth-expired'));
    throw new ApiError(response.status, detail);
  }
  if (response.status === 204) return undefined as T;
  return response.json() as Promise<T>;
}
export async function request<T>(
  path: string,
  data?: unknown,
  method = data === undefined ? 'GET' : 'POST',
  signal?: AbortSignal,
): Promise<T> {
  if (isDesktop()) {
    const { desktopRequest } = await import('./desktop');
    return desktopRequest<T>(path, data, method, signal);
  }
  const headers: Record<string, string> = {};
  if (method !== 'GET' && method !== 'HEAD') headers['X-TDM-Request'] = '1';
  if (data !== undefined) headers['Content-Type'] = 'application/json';
  const response = await fetch(path, {
    method,
    credentials: 'same-origin',
    signal,
    headers,
    body: data === undefined ? undefined : JSON.stringify(data),
  });
  return parseResponse<T>(response);
}
function toBase64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = '';
  const chunk = 0x8000;
  for (let index = 0; index < bytes.length; index += chunk) {
    binary += String.fromCharCode(...bytes.subarray(index, index + chunk));
  }
  return btoa(binary);
}
export async function uploadBinary<T>(
  path: string,
  file: Blob,
  signal?: AbortSignal,
): Promise<T> {
  if (isDesktop()) {
    const { desktopRequest } = await import('./desktop');
    const data_base64 = toBase64(await file.arrayBuffer());
    return desktopRequest<T>(path, { data_base64 }, 'POST', signal);
  }
  const response = await fetch(path, {
    method: 'POST',
    credentials: 'same-origin',
    signal,
    headers: {
      'Content-Type': file.type || 'application/octet-stream',
      'X-TDM-Request': '1',
    },
    body: file,
  });
  return parseResponse<T>(response);
}
export function safeUrl(value: string | undefined | null): string | undefined {
  if (!value) return undefined;
  try {
    const url = new URL(value);
    return ['https:', 'http:'].includes(url.protocol) && !url.username && !url.password
      ? url.href
      : undefined;
  } catch {
    return undefined;
  }
}
export function moveGame(games: string[], from: number, to: number): string[] {
  if (!Number.isInteger(to) || !Number.isInteger(from) || from < 0 || from >= games.length)
    return games;
  const next = [...games];
  const [game] = next.splice(from, 1);
  if (game !== undefined) next.splice(Math.max(0, Math.min(next.length, to)), 0, game);
  return next;
}
