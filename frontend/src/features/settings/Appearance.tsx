import { useEffect, useRef, useState } from 'react';
import { mdiDeleteOutline, mdiUpload } from '@mdi/js';
import { Icon } from '@mdi/react';
import { ApiError } from '../../shared/lib/api';
import { useAppearance, type BackgroundFit, type ThemeMode } from '../../shared/lib/appearance';
import { useT } from '../../shared/lib/i18n';
import { ActionResult, Button, Field, Input, useAction } from '../../shared/ui';

const MAX_BACKGROUND_BYTES = 10 * 1024 * 1024;

function RangeRow({
  label,
  min,
  max,
  value,
  suffix = '',
  onCommit,
}: {
  label: string;
  min: number;
  max: number;
  value: number;
  suffix?: string;
  onCommit: (value: number) => void;
}) {
  const [local, setLocal] = useState(value);
  useEffect(() => setLocal(value), [value]);
  const commit = () => {
    if (local !== value) onCommit(local);
  };
  return (
    <Field label={`${label} (${local}${suffix})`}>
      <input
        type="range"
        className="w-full accent-soft"
        min={min}
        max={max}
        value={local}
        onChange={(event) => setLocal(Number(event.target.value))}
        onPointerUp={commit}
        onKeyUp={commit}
        onBlur={commit}
      />
    </Field>
  );
}

export default function Appearance() {
  const t = useT();
  const { appearance, backgroundSrc, loaded, update, uploadBackground, deleteBackground } =
    useAppearance();
  const action = useAction();
  const fileInput = useRef<HTMLInputElement>(null);
  const [file, setFile] = useState<File | null>(null);
  const [url, setUrl] = useState('');
  const disabled = !loaded || action.busy;
  const urlValid = /^https:\/\/\S+$/i.test(url.trim());

  function upload() {
    if (!file) return;
    void action.run(async () => {
      if (file.size > MAX_BACKGROUND_BYTES) throw new ApiError(0, 'background_too_large');
      await uploadBackground(file);
      setFile(null);
      if (fileInput.current) fileInput.current.value = '';
    }, t('background_saved'));
  }

  return (
    <div className="grid min-w-0 max-w-md grid-cols-1 gap-4">
      <h2 className="font-semibold">{t('appearance')}</h2>
      <fieldset disabled={disabled} className="grid min-w-0 gap-4">
        <Field label={t('theme')}>
          <select
            className="field"
            value={appearance.theme}
            onChange={(event) => {
              action.clear();
              void action.run(() => update({ theme: event.target.value as ThemeMode }));
            }}
          >
            <option value="system">{t('theme_system')}</option>
            <option value="light">{t('theme_light')}</option>
            <option value="dark">{t('theme_dark')}</option>
          </select>
        </Field>
        <Field label={t('background_image')} help={t('background_image_help')}>
          <Input
            ref={fileInput}
            type="file"
            accept="image/png,image/jpeg,image/webp,image/gif,image/avif"
            onChange={(event) => {
              action.clear();
              setFile(event.target.files?.[0] ?? null);
            }}
          />
        </Field>
        <div className="flex flex-wrap items-center gap-2">
          <Button primary disabled={!file} onClick={upload}>
            <Icon path={mdiUpload} className="mdi-icon" />
            {t('background_upload')}
          </Button>
          <Button
            disabled={!appearance.has_uploaded_background}
            onClick={() => void action.run(() => deleteBackground(), t('background_removed'))}
          >
            <Icon path={mdiDeleteOutline} className="mdi-icon" />
            {t('background_remove')}
          </Button>
        </div>
        {backgroundSrc && (
          <div className="overflow-hidden rounded border border-divider bg-raised">
            <img src={backgroundSrc} alt="" className="h-32 w-full object-cover" />
          </div>
        )}
        <Field label={t('background_url')}>
          <Input
            type="url"
            inputMode="url"
            spellCheck={false}
            placeholder={t('background_url_placeholder')}
            value={url}
            onChange={(event) => {
              action.clear();
              setUrl(event.target.value);
            }}
          />
        </Field>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            disabled={!urlValid}
            onClick={() =>
              void action.run(async () => {
                await update({ background_url: url.trim() });
                setUrl('');
              }, t('background_saved'))
            }
          >
            {t('background_url_save')}
          </Button>
          <Button
            disabled={!appearance.background_url}
            onClick={() =>
              void action.run(() => update({ background_url: '' }), t('background_removed'))
            }
          >
            {t('background_url_clear')}
          </Button>
        </div>
        <RangeRow
          label={t('background_opacity')}
          min={0}
          max={100}
          suffix="%"
          value={appearance.background_opacity}
          onCommit={(value) => void action.run(() => update({ background_opacity: value }))}
        />
        <RangeRow
          label={t('background_blur')}
          min={0}
          max={24}
          suffix="px"
          value={appearance.background_blur}
          onCommit={(value) => void action.run(() => update({ background_blur: value }))}
        />
        <Field label={t('background_fit')}>
          <select
            className="field"
            value={appearance.background_fit}
            onChange={(event) => {
              action.clear();
              void action.run(() =>
                update({ background_fit: event.target.value as BackgroundFit }),
              );
            }}
          >
            <option value="cover">{t('background_fit_cover')}</option>
            <option value="contain">{t('background_fit_contain')}</option>
          </select>
        </Field>
      </fieldset>
      <ActionResult action={action} />
    </div>
  );
}
