import type { ActionState } from '../../shared/ui';
import { useCallback, useEffect, useState } from 'react';
import { mdiContentSave, mdiDeleteOutline, mdiChevronDown } from '@mdi/js';
import { Icon } from '@mdi/react';
import { ApiError, request } from '../../shared/lib/api';
import { useAccounts, useSharedState } from '../../app/accounts';
import AnchoredPopover from '../../shared/ui/AnchoredPopover';
import { accountName } from '../account/AccountSwitcher';
import { useT } from '../../shared/lib/i18n';
import {
  ActionResult,
  Button,
  Check,
  Field,
  HelpButton,
  Input,
  IconButton,
  Notice,
  useAction,
} from '../../shared/ui';

interface DingtalkConfiguration {
  enabled: boolean;
  include_image: boolean;
  bypass_proxy: boolean;
  notification_accounts: number[] | null;
  url_configured: boolean;
  url_hint: string;
  secret_configured: boolean;
  revision: string;
  unreadable: boolean;
}

export default function Dingtalk({ connected }: { connected: boolean }) {
  const t = useT();
  const { overview } = useAccounts();
  const accounts = (overview?.accounts ?? []).filter((account) => account.user_id !== null);
  const [selectedAccounts, setSelectedAccounts] = useSharedState<number[] | null>(
    'dingtalk.accounts',
    null,
  );
  const selectedCount = accounts.filter((account) =>
    selectedAccounts?.includes(account.user_id!),
  ).length;
  const [accountsOpen, setAccountsOpen] = useState(false);
  const closeAccounts = useCallback(() => setAccountsOpen(false), []);
  const action = useAction(
    useSharedState<ActionState>('dingtalk.action', { busy: false, error: '', success: '' }),
  );
  const [saved, setSaved] = useSharedState<DingtalkConfiguration | undefined>(
    'dingtalk.saved',
    undefined,
  );
  const [enabled, setEnabled] = useSharedState('dingtalk.enabled', false);
  const [includeImage, setIncludeImage] = useSharedState('dingtalk.image', false);
  const [bypassProxy, setBypassProxy] = useSharedState('dingtalk.bypass_proxy', true);
  const [url, setUrl] = useSharedState('dingtalk.url', '');
  const [secret, setSecret] = useSharedState('dingtalk.secret', '');
  const [clearSecret, setClearSecret] = useSharedState('dingtalk.clear_secret', false);
  const [loadFailed, setLoadFailed] = useState(false);
  const [reload, setReload] = useState(0);
  useEffect(() => {
    if (
      action.busy ||
      (saved &&
        (enabled !== saved.enabled ||
          includeImage !== saved.include_image ||
          bypassProxy !== saved.bypass_proxy ||
          JSON.stringify(selectedAccounts) !==
            JSON.stringify(saved.notification_accounts ?? null) ||
          url !== '' ||
          secret !== '' ||
          clearSecret))
    )
      return;
    const controller = new AbortController();
    setSaved(undefined);
    setUrl('');
    setSecret('');
    setClearSecret(false);
    setLoadFailed(false);
    void request<DingtalkConfiguration>('/api/dingtalk', undefined, 'GET', controller.signal)
      .then((value) => {
        if (controller.signal.aborted) return;
        setSaved(value);
        setEnabled(value.enabled);
        setIncludeImage(value.include_image);
        setBypassProxy(value.bypass_proxy);
        setSelectedAccounts(value.notification_accounts ?? null);
      })
      .catch(() => {
        if (!controller.signal.aborted) setLoadFailed(true);
      });
    return () => controller.abort();
  }, [reload]);
  const dirty =
    !!saved &&
    (enabled !== saved.enabled ||
      includeImage !== saved.include_image ||
      bypassProxy !== saved.bypass_proxy ||
      JSON.stringify(selectedAccounts) !== JSON.stringify(saved.notification_accounts ?? null) ||
      url !== '' ||
      secret !== '' ||
      clearSecret);
  async function save(remove = false) {
    if (!saved) return;
    await action.run(async () => {
      const value = await request<DingtalkConfiguration>('/api/dingtalk', {
        revision: saved.revision,
        enabled,
        include_image: includeImage,
        bypass_proxy: bypassProxy,
        notification_accounts: selectedAccounts,
        url,
        secret,
        clear_secret: clearSecret,
        remove,
      }).catch((error: unknown) => {
        if (error instanceof ApiError && error.message === 'settings_conflict')
          throw new ApiError(error.status, 'dingtalk_conflict');
        throw error;
      });
      setSaved(value);
      setEnabled(value.enabled);
      setIncludeImage(value.include_image);
      setBypassProxy(value.bypass_proxy);
      setSelectedAccounts(value.notification_accounts ?? null);
      setUrl('');
      setSecret('');
      setClearSecret(false);
    });
  }
  return (
    <section id="settings-dingtalk" className="grid min-w-0 max-w-md grid-cols-1 gap-4">
      <div className="flex items-center gap-1">
        <h2 className="font-semibold">{t('dingtalk')}</h2>
        <HelpButton label={t('dingtalk')} text={t('dingtalk_help')} />
      </div>
      {loadFailed ? (
        <Notice error>{t('gui.auth.request_failed')}</Notice>
      ) : (
        !saved && <p className="text-muted">{t('loading')}</p>
      )}
      {loadFailed && (
        <Button onClick={() => setReload((value) => value + 1)}>{t('dingtalk_retry')}</Button>
      )}
      {saved && (
        <form
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          {saved.unreadable && <Notice error>{t('gui.auth.dingtalk_storage')}</Notice>}
          <fieldset
            disabled={!connected || action.busy || saved.unreadable}
            className="grid min-w-0 gap-4"
          >
            <div className="grid gap-1">
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <Check
                  label={t('dingtalk_enabled')}
                  checked={enabled}
                  onChange={(value) => {
                    action.clear();
                    setEnabled(value);
                  }}
                />
                {enabled && (
                  <AnchoredPopover
                    label={t('dingtalk_accounts')}
                    icon={mdiChevronDown}
                    open={accountsOpen}
                    maxHeight={320}
                    onToggle={() => setAccountsOpen(!accountsOpen)}
                    onClose={closeAccounts}
                    triggerClass="button min-w-0 text-xs"
                    triggerContent={
                      <>
                        {selectedAccounts === null
                          ? t('telegram_accounts_all')
                          : selectedCount
                            ? t(
                                selectedCount === 1
                                  ? 'telegram_accounts_one'
                                  : 'telegram_accounts_count',
                                { count: selectedCount },
                              )
                            : t('telegram_accounts_none')}
                        <Icon path={mdiChevronDown} className="mdi-icon size-4!" />
                      </>
                    }
                  >
                    <div className="shrink-0 border-b border-divider px-3 py-2">
                      <Check
                        label={t('telegram_accounts_all')}
                        checked={selectedAccounts === null}
                        onChange={(value) => {
                          action.clear();
                          setSelectedAccounts(value ? null : []);
                        }}
                      />
                    </div>
                    <div className="min-h-0 overflow-y-auto overscroll-contain p-3 space-y-2">
                      {accounts.map((account) => (
                        <Check
                          key={account.id}
                          label={accountName(account)}
                          checked={
                            selectedAccounts === null || selectedAccounts.includes(account.user_id!)
                          }
                          onChange={(value) => {
                            action.clear();
                            const ids = selectedAccounts ?? accounts.map((entry) => entry.user_id!);
                            setSelectedAccounts(
                              value
                                ? [...new Set([...ids, account.user_id!])].sort((a, b) => a - b)
                                : ids.filter((id) => id !== account.user_id),
                            );
                          }}
                        />
                      ))}
                      {!accounts.length && (
                        <p className="text-muted text-xs">{t('accounts_empty')}</p>
                      )}
                    </div>
                  </AnchoredPopover>
                )}
              </div>
              <Check
                label={t('dingtalk_include_image')}
                checked={includeImage}
                onChange={(value) => {
                  action.clear();
                  setIncludeImage(value);
                }}
              />
              <Check
                label={t('dingtalk_bypass_proxy')}
                checked={bypassProxy}
                onChange={(value) => {
                  action.clear();
                  setBypassProxy(value);
                }}
              />
            </div>
            <Field label={t('dingtalk_url')}>
              <Input
                type="password"
                autoComplete="new-password"
                spellCheck={false}
                maxLength={2048}
                placeholder={
                  saved.url_configured
                    ? saved.url_hint || t('dingtalk_url_saved')
                    : 'https://oapi.dingtalk.com/robot/send?access_token=...'
                }
                value={url}
                onChange={(event) => {
                  action.clear();
                  setUrl(event.target.value);
                }}
              />
            </Field>
            <Field label={t('dingtalk_secret')}>
              <Input
                type="password"
                autoComplete="new-password"
                spellCheck={false}
                maxLength={256}
                disabled={clearSecret}
                placeholder={
                  clearSecret
                    ? t('dingtalk_secret_clearing')
                    : saved.secret_configured
                      ? t('dingtalk_secret_saved')
                      : 'SEC...'
                }
                value={secret}
                onChange={(event) => {
                  action.clear();
                  setSecret(event.target.value);
                }}
              />
            </Field>
            {saved.secret_configured && (
              <Check
                label={t('dingtalk_clear_secret')}
                checked={clearSecret}
                onChange={(value) => {
                  action.clear();
                  setClearSecret(value);
                  if (value) setSecret('');
                }}
              />
            )}
            <div className="flex flex-wrap items-center gap-2">
              <Button type="submit" primary disabled={!dirty}>
                <Icon path={mdiContentSave} className="mdi-icon" />
                {t('dingtalk_save')}
              </Button>
              <Button
                disabled={dirty || !saved.enabled}
                onClick={() =>
                  void action.run(() => request('/api/dingtalk/test', {}), t('dingtalk_test_sent'))
                }
              >
                {t('dingtalk_test')}
              </Button>
              {saved.url_configured && (
                <IconButton
                  path={mdiDeleteOutline}
                  label={t('dingtalk_remove')}
                  onClick={() => void save(true)}
                />
              )}
            </div>
          </fieldset>
          <ActionResult action={action} />
        </form>
      )}
    </section>
  );
}
