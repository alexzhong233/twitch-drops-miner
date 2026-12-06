import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { request, uploadBinary } from './api';
import { isDesktop } from './platform';

export type ThemeMode = 'dark' | 'light' | 'system';
export type ResolvedTheme = 'dark' | 'light';
export type BackgroundFit = 'cover' | 'contain';

export interface AppearanceView {
  theme: ThemeMode;
  background_url: string;
  background_opacity: number;
  background_blur: number;
  background_fit: BackgroundFit;
  has_uploaded_background: boolean;
  background_version: string;
}

export type AppearancePatch = Partial<
  Pick<
    AppearanceView,
    'theme' | 'background_url' | 'background_opacity' | 'background_blur' | 'background_fit'
  >
>;

interface AppearanceContextValue {
  appearance: AppearanceView;
  resolvedTheme: ResolvedTheme;
  backgroundSrc: string | null;
  loaded: boolean;
  sync: () => Promise<void>;
  update: (patch: AppearancePatch) => Promise<AppearanceView>;
  uploadBackground: (file: File) => Promise<AppearanceView>;
  deleteBackground: () => Promise<AppearanceView>;
  toggleTheme: () => Promise<void>;
}

const THEME_KEY = 'tdm.theme';
const THEME_COLORS: Record<ResolvedTheme, string> = {
  dark: '#1c1c1e',
  light: '#f4f4f6',
};

const DEFAULT_APPEARANCE: AppearanceView = {
  theme: 'dark',
  background_url: '',
  background_opacity: 25,
  background_blur: 0,
  background_fit: 'cover',
  has_uploaded_background: false,
  background_version: '',
};

const Context = createContext<AppearanceContextValue | null>(null);

function isThemeMode(value: string | null | undefined): value is ThemeMode {
  return value === 'system' || value === 'dark' || value === 'light';
}

function resolveTheme(mode: ThemeMode): ResolvedTheme {
  if (mode !== 'system') return mode;
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  }
  return 'dark';
}

function applyRootTheme(theme: ResolvedTheme) {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  root.dataset.theme = theme;
  root.style.colorScheme = theme;
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', THEME_COLORS[theme]);
}

function storedTheme(): ThemeMode {
  try {
    const saved = localStorage.getItem(THEME_KEY);
    if (isThemeMode(saved)) return saved;
  } catch {
    /* Browser storage may be unavailable. */
  }
  return 'dark';
}

export function initAppearanceFromStorage(): ThemeMode {
  const theme = storedTheme();
  applyRootTheme(resolveTheme(theme));
  return theme;
}

function base64ToBlob(data: string, type: string): Blob {
  const binary = atob(data);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index++) bytes[index] = binary.charCodeAt(index);
  return new Blob([bytes], { type: type || 'application/octet-stream' });
}

export function AppearanceProvider({ children }: { children: ReactNode }) {
  const [appearance, setAppearance] = useState<AppearanceView>(() => ({
    ...DEFAULT_APPEARANCE,
    theme: initAppearanceFromStorage(),
  }));
  const [resolvedTheme, setResolvedTheme] = useState<ResolvedTheme>(() =>
    resolveTheme(appearance.theme),
  );
  const [backgroundSrc, setBackgroundSrc] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(false);
  const appearanceRef = useRef(appearance);
  appearanceRef.current = appearance;

  useEffect(() => {
    try {
      localStorage.setItem(THEME_KEY, appearance.theme);
    } catch {
      /* Browser storage may be unavailable. */
    }
    const updateResolved = () => {
      const resolved = resolveTheme(appearance.theme);
      setResolvedTheme(resolved);
      applyRootTheme(resolved);
    };
    updateResolved();
    if (appearance.theme !== 'system' || typeof window === 'undefined' || !window.matchMedia) {
      return;
    }
    const query = window.matchMedia('(prefers-color-scheme: light)');
    query.addEventListener('change', updateResolved);
    return () => query.removeEventListener('change', updateResolved);
  }, [appearance.theme]);

  useEffect(() => {
    if (appearance.has_uploaded_background && appearance.background_version) {
      if (!isDesktop()) {
        setBackgroundSrc(
          `/api/appearance/background?v=${encodeURIComponent(appearance.background_version)}`,
        );
        return;
      }
      let objectUrl: string | undefined;
      let cancelled = false;
      void (async () => {
        try {
          const image = await request<{
            content_type: string | null;
            data_base64: string | null;
          }>('/api/appearance/background', undefined, 'GET');
          if (cancelled || !image.data_base64) {
            if (!cancelled) setBackgroundSrc(null);
            return;
          }
          objectUrl = URL.createObjectURL(
            base64ToBlob(image.data_base64, image.content_type ?? 'image/png'),
          );
          setBackgroundSrc(objectUrl);
        } catch {
          if (!cancelled) setBackgroundSrc(null);
        }
      })();
      return () => {
        cancelled = true;
        if (objectUrl) URL.revokeObjectURL(objectUrl);
      };
    }
    setBackgroundSrc(appearance.background_url || null);
  }, [
    appearance.has_uploaded_background,
    appearance.background_version,
    appearance.background_url,
  ]);

  useEffect(() => {
    if (typeof document === 'undefined') return;
    const root = document.documentElement;
    if (!backgroundSrc) {
      root.removeAttribute('data-has-background');
      root.style.removeProperty('--app-bg-image');
      root.style.removeProperty('--app-bg-opacity');
      root.style.removeProperty('--app-bg-blur');
      root.style.removeProperty('--app-bg-size');
      return;
    }
    root.dataset.hasBackground = 'true';
    root.style.setProperty('--app-bg-image', `url("${backgroundSrc.replaceAll('"', '\\"')}")`);
    root.style.setProperty(
      '--app-bg-opacity',
      String(Math.max(0, Math.min(100, appearance.background_opacity)) / 100),
    );
    root.style.setProperty('--app-bg-blur', `${Math.max(0, appearance.background_blur)}px`);
    root.style.setProperty('--app-bg-size', appearance.background_fit);
  }, [
    backgroundSrc,
    appearance.background_opacity,
    appearance.background_blur,
    appearance.background_fit,
  ]);

  const applyView = useCallback((view: AppearanceView) => {
    setAppearance(view);
    setLoaded(true);
    return view;
  }, []);

  const sync = useCallback(async () => {
    const view = await request<AppearanceView>('/api/appearance', undefined, 'GET');
    applyView(view);
  }, [applyView]);

  const update = useCallback(
    async (patch: AppearancePatch) => {
      const current = appearanceRef.current;
      const payload = {
        theme: patch.theme ?? current.theme,
        background_url: patch.background_url ?? current.background_url,
        background_opacity: patch.background_opacity ?? current.background_opacity,
        background_blur: patch.background_blur ?? current.background_blur,
        background_fit: patch.background_fit ?? current.background_fit,
      };
      const view = await request<AppearanceView>('/api/appearance', payload, 'POST');
      return applyView(view);
    },
    [applyView],
  );

  const uploadBackground = useCallback(
    async (file: File) => {
      const view = await uploadBinary<AppearanceView>('/api/appearance/background', file);
      return applyView(view);
    },
    [applyView],
  );

  const deleteBackground = useCallback(async () => {
    const view = await request<AppearanceView>('/api/appearance/background', undefined, 'DELETE');
    return applyView(view);
  }, [applyView]);

  const toggleTheme = useCallback(async () => {
    const next: ThemeMode = resolvedTheme === 'dark' ? 'light' : 'dark';
    setAppearance((current) => ({ ...current, theme: next }));
    try {
      await update({ theme: next });
    } catch {
      /* Local theme stays applied if not authenticated or offline. */
    }
  }, [resolvedTheme, update]);

  const value = useMemo<AppearanceContextValue>(
    () => ({
      appearance,
      resolvedTheme,
      backgroundSrc,
      loaded,
      sync,
      update,
      uploadBackground,
      deleteBackground,
      toggleTheme,
    }),
    [
      appearance,
      resolvedTheme,
      backgroundSrc,
      loaded,
      sync,
      update,
      uploadBackground,
      deleteBackground,
      toggleTheme,
    ],
  );

  return (
    <Context value={value}>
      <div className="app-backdrop" aria-hidden="true" />
      {children}
    </Context>
  );
}

export function useAppearance(): AppearanceContextValue {
  const value = useContext(Context);
  if (!value) throw new Error('useAppearance must be used within AppearanceProvider');
  return value;
}
