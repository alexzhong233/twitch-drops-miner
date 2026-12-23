import { pageScrollElement } from '../../shared/ui/pageScroll';
import { Link } from '../../app/accountNavigation';
import { useLocation } from 'react-router';
import { Icon } from '@mdi/react';
import { useEffect, useRef, useState } from 'react';
import { mdiArrowLeft, mdiPriorityHigh, mdiReload } from '@mdi/js';
import type { Settings as SettingsData, GameMetadata } from '../../shared/lib/types';
import { useAccountState } from '../../app/accounts';
import { useMiner } from '../../app/MinerProvider';
import { useT } from '../../shared/lib/i18n';
import { GamePriorities } from './GamePriorities';
import SearchPicker from '../../shared/ui/SearchPicker';
import { lookupGames, useDirectorySearch } from './useDirectorySearch';
import {
  ActionResult,
  Button,
  Check,
  Dialog,
  Field,
  HelpButton,
  IconButton,
  useAction,
} from '../../shared/ui/index';

export default function MiningPreferences() {
  const { data, connected, autosave, request } = useMiner();
  const t = useT();
  const fromSettings = useLocation().state?.preferencesFromSettings === true;
  const settings = data!.settings;
  const draft = autosave.draft ?? settings;
  const gameKey = (name: string) => settings.game_keys?.[name] ?? name.toLowerCase();
  const selectedNames = JSON.stringify(draft.games_to_watch);
  const change = autosave.change;
  const priorityGames = draft.priority_games ?? [];
  function togglePriority(game: string) {
    change(
      'priority_games',
      priorityGames.some((item) => gameKey(item) === gameKey(game))
        ? priorityGames.filter((item) => gameKey(item) !== gameKey(game))
        : [...priorityGames, game],
    );
  }
  function changeGames(games: string[]) {
    change('games_to_watch', games);
    const keep = new Set(games.map(gameKey));
    if (priorityGames.some((item) => !keep.has(gameKey(item))))
      change(
        'priority_games',
        priorityGames.filter((item) => keep.has(gameKey(item))),
      );
  }
  const heading = useRef<HTMLHeadingElement>(null);
  const gameList = useRef<HTMLDivElement>(null);
  useEffect(() => {
    pageScrollElement().scrollTo(0, 0);
    heading.current?.focus({ preventScroll: true });
  }, []);
  const [ignoredText, setIgnoredText] = useAccountState(
    'preferences.ignored',
    draft.drop_name_blacklist.join('\n'),
  );
  const [editingIgnored, setEditingIgnored] = useAccountState('preferences.editingIgnored', false);
  useEffect(() => {
    if (!editingIgnored) setIgnoredText(draft.drop_name_blacklist.join('\n'));
  }, [draft.drop_name_blacklist, editingIgnored]);
  const [search, setSearch] = useAccountState('preferences.search', '');
  const [gameError, setGameError] = useState('');
  const directory = useDirectorySearch<GameMetadata>(
    '/api/games',
    search,
    connected,
    data?.login.user_id,
  );
  useEffect(() => {
    if (!connected || !data?.login.user_id) return;
    const known = new Set((draft.game_metadata ?? []).map((game) => gameKey(game.name)));
    const missing = draft.games_to_watch.filter((name) => !known.has(gameKey(name)));
    if (!missing.length) return;
    const controller = new AbortController();
    void lookupGames(missing, controller.signal, request)
      .then((games) => {
        if (!controller.signal.aborted && games.length) {
          change('game_metadata', (current) => [
            ...current,
            ...games.filter(
              (game) => !current.some((saved) => gameKey(saved.name) === gameKey(game.name)),
            ),
          ]);
        }
      })
      .catch(() => {
        /* Existing covers and manual names remain usable; retry on the next visit. */
      });
    return () => controller.abort();
  }, [connected, data?.login.user_id, selectedNames]);
  const [confirmation, setConfirmation] = useState<{
    title: string;
    text: string;
    action: () => Promise<unknown>;
  } | null>(null);
  const command = useAction();
  function addGame(name: string, metadata?: GameMetadata) {
    change('games_to_watch', (games) =>
      games.some((game) => gameKey(game) === gameKey(name)) ? games : [...games, name],
    );
    if (metadata)
      change('game_metadata', (games) => [
        metadata,
        ...games.filter((game) => gameKey(game.name) !== gameKey(name)),
      ]);
    setSearch('');
    setGameError('');
  }
  function resolveGame() {
    const name = search.trim();
    if (!name || directory.loading) return;
    if (draft.games_to_watch.some((game) => gameKey(game) === gameKey(name))) {
      setSearch('');
      return;
    }
    const matches = available.map((game) => game.name);
    const exact = matches.find((item) => gameKey(item) === gameKey(name));
    const selected = exact ?? (matches.length === 1 ? matches[0] : undefined);
    if (selected) {
      if (!draft.games_to_watch.includes(selected))
        addGame(selected, available.find((game) => game.name === selected)?.metadata);
      return;
    }
    if (matches.length > 1) {
      setGameError(t('gui.settings.multiple_games_found'));
      return;
    }
    setConfirmation({
      title: t('gui.settings.add_game'),
      text: t('gui.settings.manual_game_warning', { game: name }),
      action: async () => {
        addGame(name);
      },
    });
  }
  const available = [
    ...new Map(
      [
        ...(settings.games_available ?? [])
          .filter((game) => game.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()))
          .map((name) => ({
            name,
            metadata: undefined as GameMetadata | undefined,
            image: data?.campaigns.find((c) => c.game_name === name)?.game_box_art_url,
          })),
        ...directory.items.map((metadata) => ({
          name: metadata.name,
          metadata,
          image: metadata.box_art_url,
        })),
      ].map((game) => [gameKey(game.name), game]),
    ).values(),
  ].filter((game) => !draft.games_to_watch.some((name) => gameKey(name) === gameKey(game.name)));
  return (
    <div className="flex flex-col gap-5 lg:min-h-0 lg:flex-1">
      <header className="flex shrink-0 items-center gap-3">
        <Link
          to={fromSettings ? '/settings' : '/'}
          state={fromSettings ? { settingsFocus: 'mining' } : undefined}
          className="icon-button"
          aria-label={t(fromSettings ? 'back_to_settings' : 'back_to_mining')}
          title={t(fromSettings ? 'back_to_settings' : 'back_to_mining')}
        >
          <Icon path={mdiArrowLeft} className="mdi-icon" />
        </Link>
        <h1 ref={heading} tabIndex={-1} className="text-[22px] font-semibold">
          {t('mining_preferences')}
        </h1>
      </header>
      <section
        id="priorities"
        className="panel relative p-5 lg:min-h-0 lg:flex-1 lg:overflow-hidden"
        aria-label={t('mining_preferences')}
      >
        <form className="lg:h-full" onSubmit={(event) => event.preventDefault()}>
          <div className="grid min-w-0 gap-6 lg:h-full lg:grid-cols-2 lg:grid-rows-[minmax(0,1fr)]">
            <div
              role="group"
              aria-label={t('game_priorities')}
              tabIndex={!connected ? 0 : undefined}
              className="preferences-games relative flex min-h-0 min-w-0 flex-col gap-4 focus-visible:bg-field"
            >
              <div className="flex min-h-0 flex-col gap-2">
                <div className="flex shrink-0 flex-wrap justify-end gap-2">
                  <SearchPicker
                    label={t('gui.settings.search_games')}
                    actionLabel={t('game_add_manually', { game: search.trim() })}
                    maxLength={100}
                    disabled={!connected}
                    loading={directory.loading}
                    ready={
                      !data?.login.user_id ||
                      !!gameError ||
                      available.length > 0 ||
                      directory.complete
                    }
                    options={available.map((game) => ({ ...game, id: game.name }))}
                    onSelect={(game) => addGame(game.name, game.metadata)}
                    onResolve={resolveGame}
                    value={search}
                    onChange={(value) => {
                      setSearch(value);
                      setGameError('');
                    }}
                  >
                    {gameError && (
                      <p role="alert" className="muted px-3 py-2">
                        {gameError}
                      </p>
                    )}
                    {directory.complete && !directory.error && !available.length && (
                      <p role="status" className="muted px-3 py-2">
                        {t('game_search_empty')}
                      </p>
                    )}
                    {directory.error && (
                      <div
                        role="status"
                        className="flex items-center gap-2 px-3 py-2 text-[13px] text-muted"
                      >
                        <span>{t('game_search_failed')}</span>
                        <IconButton path={mdiReload} label={t('retry')} onClick={directory.retry} />
                      </div>
                    )}
                  </SearchPicker>
                  <div
                    className="icon-button has-[:disabled]:opacity-50"
                    title={`${t('mining_priority')}: ${t(`priority_${draft.mining_priority_mode}`)}`}
                  >
                    <Icon className="mdi-icon pointer-events-none" path={mdiPriorityHigh} />
                    <select
                      className="icon-select absolute inset-0 size-full cursor-pointer opacity-0 disabled:cursor-default"
                      aria-label={t('mining_priority')}
                      aria-describedby="mining-priority-details-text"
                      disabled={!connected}
                      value={draft.mining_priority_mode}
                      onChange={(event) =>
                        change(
                          'mining_priority_mode',
                          event.target.value as SettingsData['mining_priority_mode'],
                        )
                      }
                    >
                      {(['manual', 'short_events', 'ending_soonest'] as const).map((mode) => (
                        <option key={mode} value={mode}>
                          {t(`priority_${mode}`)}
                        </option>
                      ))}
                    </select>
                  </div>
                  <HelpButton
                    id="mining-priority-details"
                    label={t('mining_priority')}
                    text={t(`priority_${draft.mining_priority_mode}_help`)}
                  />
                </div>
              </div>
              <p className="muted text-[13px]">{t('high_priority_help')}</p>
              <div
                ref={gameList}
                role="region"
                aria-label={t('game_priorities')}
                tabIndex={0}
                className="panel-inset scroll-list relative max-h-[440px] min-h-0 scroll-py-1 overflow-y-auto focus-visible:bg-field lg:max-h-none lg:flex-1 lg:overscroll-y-contain"
              >
                <fieldset disabled={!connected}>
                  <GamePriorities
                    games={draft.games_to_watch}
                    campaigns={data?.campaigns ?? []}
                    metadata={draft.game_metadata ?? []}
                    gameKeys={settings.game_keys}
                    priorityGames={priorityGames}
                    onTogglePriority={togglePriority}
                    onChange={changeGames}
                    scrollContainer={gameList}
                  />
                </fieldset>
              </div>
            </div>
            <div
              role="group"
              aria-label={t('mining_preferences')}
              tabIndex={!connected ? 0 : undefined}
              className="relative min-h-0 min-w-0 focus-visible:bg-field lg:overflow-y-auto"
            >
              <div className="space-y-5">
                <div className="flex items-center gap-1">
                  <Check
                    label={t('auto_claim_drops')}
                    checked={draft.auto_claim_drops}
                    disabled={!connected}
                    onChange={(value) => change('auto_claim_drops', value)}
                  />
                  <HelpButton label={t('auto_claim_drops')} text={t('auto_claim_drops_help')} />
                </div>
                <Field
                  label={t('priority_probe_interval')}
                  detail={t('priority_probe_interval_help')}
                >
                  <select
                    className="field"
                    value={draft.priority_probe_interval_seconds ?? 0}
                    disabled={!connected}
                    onChange={(event) =>
                      change('priority_probe_interval_seconds', Number(event.target.value))
                    }
                  >
                    {[0, 60, 120, 300, 600].map((seconds) => (
                      <option key={seconds} value={seconds}>
                        {seconds === 0
                          ? t('priority_probe_off')
                          : t('duration_minutes', { minutes: seconds / 60 })}
                      </option>
                    ))}
                  </select>
                </Field>
                <Field
                  label={t('preempt_buffer_minutes')}
                  detail={t('preempt_buffer_minutes_help')}
                >
                  <input
                    type="number"
                    className="field"
                    min={0}
                    max={240}
                    step={1}
                    value={draft.preempt_buffer_minutes ?? 0}
                    disabled={!connected}
                    onChange={(event) => {
                      const value = Number(event.target.value);
                      if (!Number.isFinite(value)) return;
                      change(
                        'preempt_buffer_minutes',
                        Math.max(0, Math.min(240, Math.trunc(value))),
                      );
                    }}
                  />
                </Field>
                <div className="flex items-center gap-1">
                  <Check
                    label={t('skip_insufficient_time')}
                    checked={draft.skip_insufficient_time}
                    disabled={!connected}
                    onChange={(value) => change('skip_insufficient_time', value)}
                  />
                  <HelpButton
                    label={t('skip_insufficient_time')}
                    text={t('skip_insufficient_time_help')}
                  />
                </div>
                <fieldset disabled={!connected} className="space-y-2">
                  <legend className="flex items-center gap-1 text-[13px] font-medium">
                    {t('progress_display')}
                    <HelpButton label={t('progress_display')} text={t('progress_countdown_help')} />
                  </legend>
                  <div className="flex flex-wrap gap-x-6">
                    <Check
                      label={t('show_progress_percentage')}
                      checked={draft.show_progress_percentage}
                      onChange={(value) => change('show_progress_percentage', value)}
                    />
                    <Check
                      label={t('show_progress_time')}
                      checked={draft.show_progress_time ?? true}
                      onChange={(value) => change('show_progress_time', value)}
                    />
                    <Check
                      label={t('show_progress_countdown')}
                      checked={draft.show_progress_countdown ?? false}
                      onChange={(value) => change('show_progress_countdown', value)}
                    />
                  </div>
                </fieldset>
                <Field label={t('progress_time_format')}>
                  <select
                    className="field"
                    value={draft.progress_time_format}
                    disabled={!connected || draft.show_progress_time === false}
                    onChange={(event) =>
                      change(
                        'progress_time_format',
                        event.target.value as SettingsData['progress_time_format'],
                      )
                    }
                  >
                    <option value="minutes">{t('progress_time_minutes')}</option>
                    <option value="hours_minutes">{t('progress_time_hours_minutes')}</option>
                  </select>
                </Field>
                <fieldset
                  disabled={!connected}
                  aria-label={t('auto_mine_types')}
                  className="space-y-2"
                >
                  <legend className="text-[13px] font-medium">
                    <span className="flex items-center gap-1">
                      {t('auto_mine_types')}
                      <HelpButton label={t('auto_mine_types')} text={t('auto_mine_types_help')} />
                    </span>
                  </legend>
                  <div className="flex flex-wrap gap-x-6">
                    <Check
                      label={t('reward_badges')}
                      checked={draft.auto_mine_badges}
                      onChange={(value) => change('auto_mine_badges', value)}
                    />
                    <Check
                      label={t('reward_emotes')}
                      checked={draft.auto_mine_emotes}
                      onChange={(value) => change('auto_mine_emotes', value)}
                    />
                  </div>
                </fieldset>
                <fieldset disabled={!connected}>
                  <legend className="mb-2 text-[13px] font-medium">
                    {t('gui.settings.mining_benefits')}
                  </legend>
                  <div className="flex flex-wrap gap-x-6">
                    {[
                      ['BADGE', 'badges'],
                      ['EMOTE', 'emotes'],
                      ['DIRECT_ENTITLEMENT', 'items'],
                      ['UNKNOWN', 'other'],
                    ].map(
                      ([key, label]) =>
                        key && (
                          <Check
                            key={key}
                            label={t(`reward_${label}`)}
                            checked={draft.mining_benefits[key] ?? true}
                            onChange={(value) =>
                              change('mining_benefits', { ...draft.mining_benefits, [key]: value })
                            }
                          />
                        ),
                    )}
                  </div>
                </fieldset>
                <Field
                  label={t('gui.settings.drop_name_blacklist')}
                  detail={t('gui.settings.drop_name_blacklist_help')}
                >
                  <textarea
                    className="field"
                    disabled={!connected}
                    value={ignoredText}
                    onFocus={() => setEditingIgnored(true)}
                    onBlur={() => setEditingIgnored(false)}
                    onChange={(event) => {
                      setIgnoredText(event.target.value);
                      change('drop_name_blacklist', event.target.value.split('\n'));
                    }}
                  />
                </Field>
                <fieldset disabled={!connected} className="space-y-3">
                  <legend className="flex items-center gap-1 text-[13px] font-medium">
                    {t('mining_hours')}
                    <HelpButton label={t('mining_hours')} text={t('mining_hours_help')} />
                  </legend>
                  <Check
                    label={t('mining_hours_enabled')}
                    checked={draft.mining_hours?.enabled ?? false}
                    onChange={(value) =>
                      change('mining_hours', {
                        enabled: value,
                        start: draft.mining_hours?.start ?? '08:00',
                        end: draft.mining_hours?.end ?? '22:00',
                      })
                    }
                  />
                  {draft.mining_hours?.enabled && (
                    <div className="flex flex-wrap gap-3">
                      <Field label={t('mining_hours_start')}>
                        <input
                          type="time"
                          className="field"
                          value={draft.mining_hours?.start ?? '08:00'}
                          onChange={(event) =>
                            change('mining_hours', {
                              enabled: true,
                              start: event.target.value,
                              end: draft.mining_hours?.end ?? '22:00',
                            })
                          }
                        />
                      </Field>
                      <Field label={t('mining_hours_end')}>
                        <input
                          type="time"
                          className="field"
                          value={draft.mining_hours?.end ?? '22:00'}
                          onChange={(event) =>
                            change('mining_hours', {
                              enabled: true,
                              start: draft.mining_hours?.start ?? '08:00',
                              end: event.target.value,
                            })
                          }
                        />
                      </Field>
                    </div>
                  )}
                </fieldset>
                <fieldset disabled={!connected} className="space-y-2">
                  <div className="flex items-center gap-1">
                    <Check
                      label={t('prefer_followed_channels')}
                      checked={draft.prefer_followed_channels ?? false}
                      onChange={(value) => change('prefer_followed_channels', value)}
                    />
                    <HelpButton
                      label={t('prefer_followed_channels')}
                      text={t('prefer_followed_channels_help')}
                    />
                  </div>
                  <div className="flex items-center gap-1">
                    <Check
                      label={t('skip_banned_channels')}
                      checked={draft.skip_banned_channels ?? false}
                      onChange={(value) => change('skip_banned_channels', value)}
                    />
                    <HelpButton
                      label={t('skip_banned_channels')}
                      text={t('skip_banned_channels_help')}
                    />
                  </div>
                  <div className="flex items-center gap-1">
                    <Check
                      label={t('enable_open_reward_campaigns')}
                      checked={draft.enable_open_reward_campaigns ?? false}
                      onChange={(value) => change('enable_open_reward_campaigns', value)}
                    />
                    <HelpButton
                      label={t('enable_open_reward_campaigns')}
                      text={t('enable_open_reward_campaigns_help')}
                    />
                  </div>
                </fieldset>
              </div>
            </div>
          </div>
        </form>
      </section>
      <Dialog
        open={confirmation !== null}
        title={confirmation?.title ?? ''}
        onClose={() => setConfirmation(null)}
      >
        <p className="text-muted">{confirmation?.text}</p>
        <div className="mt-5 flex justify-end gap-2">
          <Button onClick={() => setConfirmation(null)}>{t('cancel')}</Button>
          <Button
            primary
            disabled={command.busy}
            onClick={() =>
              void command.run(async () => {
                await confirmation?.action();
                setConfirmation(null);
              })
            }
          >
            {t('gui.settings.confirm_btn')}
          </Button>
        </div>
        <ActionResult action={command} />
      </Dialog>
    </div>
  );
}
