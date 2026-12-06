import { Link } from '../../app/accountNavigation';
import MiningPreferences from './MiningPreferences';
import UpNext, { type useUpNextState } from './UpNext';
import ChannelPicker from './ChannelPicker';
import { CampaignLink } from '../campaigns/CampaignLink';
import { Icon } from '@mdi/react';
import { useCallback, useEffect, useRef, useState } from 'react';
import { useSearchParams } from 'react-router';
import {
  mdiPencil,
  mdiRefreshAuto,
  mdiPlayCircleOutline,
  mdiPause,
  mdiPlay,
  mdiClockOutline,
  mdiChevronLeft,
  mdiChevronRight,
} from '@mdi/js';
import AnchoredPopover from '../../shared/ui/AnchoredPopover';
import { InventoryRefreshButton } from '../../shared/ui/InventoryRefreshButton';
import { useMiner } from '../../app/MinerProvider';
import { useT } from '../../shared/lib/i18n';
import { ProgressReadout } from '../../shared/ui/ProgressReadout';
import {
  Art,
  IconButton,
  Empty,
  ProgressBar,
  Search,
  Notice,
  useAction,
  dateTime,
  ConfirmedTime,
} from '../../shared/ui/index';
export default function Mining({ upNext }: { upNext: ReturnType<typeof useUpNextState> }) {
  const { data, connected, autosave, request } = useMiner();
  const t = useT();
  const [params, setParams] = useSearchParams();
  const edit = params.get('edit') === 'priorities';
  const editLink = useRef<HTMLAnchorElement>(null);
  const previousEdit = useRef(edit);
  useEffect(() => {
    if (previousEdit.current && !edit) editLink.current?.focus({ preventScroll: true });
    previousEdit.current = edit;
  }, [edit]);
  const search = params.get('q') ?? '';
  const channelList = useRef<HTMLDivElement>(null);
  function setSearch(value: string) {
    const next = new URLSearchParams(params);
    value ? next.set('q', value) : next.delete('q');
    next.delete('channels_page');
    channelList.current?.scrollTo({ top: 0 });
    setParams(next, { replace: true });
  }
  function setChannelPage(page: number) {
    const next = new URLSearchParams(params);
    page ? next.set('channels_page', String(page)) : next.delete('channels_page');
    channelList.current?.scrollTo({ top: 0 });
    setParams(next, { replace: true });
  }
  const [enterChannel, setEnterChannel] = useState(false);
  const [pauseMenuOpen, setPauseMenuOpen] = useState(false);
  const closePauseMenu = useCallback(() => setPauseMenuOpen(false), []);
  const action = useAction();
  if (!data) return <Empty title={t('loading')} />;
  if (edit) return <MiningPreferences />;
  const progress = data.current_drop;
  const timedUntil =
    data.mining?.paused_until ||
    (data.settings.mining_paused_until &&
    new Date(data.settings.mining_paused_until).getTime() > Date.now()
      ? data.settings.mining_paused_until
      : null);
  const schedulePaused =
    data.mining?.pause_reason === 'schedule' ||
    (data.mining?.state === 'paused' &&
      !!data.settings.mining_hours?.enabled &&
      !data.settings.mining_paused &&
      !timedUntil);
  const resuming =
    !data.settings.mining_paused &&
    !timedUntil &&
    !schedulePaused &&
    data.mining?.state === 'paused';
  const paused = data.settings.mining_paused || !!timedUntil || schedulePaused || resuming;
  const deferredPriorityGame = data.mining?.deferred_priority_game ?? '';
  const pauseBusy = autosave.pending || autosave.busy || resuming;
  function pauseForMinutes(minutes: number) {
    setPauseMenuOpen(false);
    autosave.changeMany({
      mining_paused: false,
      mining_paused_until: new Date(Date.now() + minutes * 60_000).toISOString(),
    });
  }
  function pauseUntilTomorrow() {
    setPauseMenuOpen(false);
    const tomorrow = new Date();
    tomorrow.setHours(24, 0, 0, 0);
    autosave.changeMany({
      mining_paused: false,
      mining_paused_until: tomorrow.toISOString(),
    });
  }
  const campaign = data.campaigns.find((item) => item.id === progress?.campaign_id);
  const reward = campaign?.drops.find((drop) => drop.id === progress?.drop_id);
  const watching = data.channels.find((channel) => channel.watching);
  const watchingLabel = watching && (
    <span>
      {t('watching_now')}{' '}
      <a
        className="hover:underline"
        href={`https://www.twitch.tv/${encodeURIComponent(watching.login || watching.name)}`}
        target="_blank"
        rel="noreferrer"
      >
        {watching.name}
      </a>
    </span>
  );
  const channels = data.channels
    .filter((channel) =>
      `${channel.name} ${channel.game ?? ''}`
        .toLocaleLowerCase()
        .includes(search.toLocaleLowerCase()),
    )
    .sort(
      (a, b) => Number(b.watching) - Number(a.watching) || (b.viewers ?? -1) - (a.viewers ?? -1),
    );
  const channelPages = Math.max(1, Math.ceil(channels.length / 25));
  const requestedPage = Number(params.get('channels_page') ?? 0);
  const channelPage = Number.isSafeInteger(requestedPage)
    ? Math.max(0, Math.min(requestedPage, channelPages - 1))
    : 0;
  return (
    <div className="mining-workspace flex flex-col gap-5 xl:min-h-0 xl:flex-1">
      <header className="flex shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-1">
        <h1 className="text-[22px] font-semibold">{t('mining')}</h1>
        <InventoryRefreshButton />
      </header>
      <section className="panel shrink-0 p-4 md:px-5 md:py-6" aria-labelledby="mining-heading">
        <div className="mb-4 flex flex-wrap items-center justify-between gap-x-3 gap-y-2 md:mb-5">
          <h2 id="mining-heading" className="section-title">
            {t(paused ? 'paused' : 'now_mining')}
          </h2>
          <div className="ms-auto flex flex-wrap items-center justify-end gap-x-3 gap-y-2">
            {progress?.confirmed_at && (
              <ConfirmedTime
                value={progress.confirmed_at}
                className="text-right text-xs text-subtle"
              />
            )}
            {data.manual_mode.active || data.manual_mode.pending_channel ? (
              <div className="flex items-center gap-2">
                <div className="text-right">
                  <span className="muted">{t('manual')}</span>
                  {data.manual_mode.expires_at && (
                    <p className="text-xs text-muted">
                      {t('gui.channels.auto_at', {
                        time: dateTime(data.manual_mode.expires_at, true),
                      })}
                    </p>
                  )}
                </div>
                <IconButton
                  path={mdiRefreshAuto}
                  label={t('gui.progress.return_to_auto')}
                  disabled={!connected || action.busy}
                  onClick={() => void action.run(() => request('/api/mode/exit-manual', {}))}
                />
              </div>
            ) : (
              <span
                role="img"
                aria-label={t('automatic')}
                title={t('automatic')}
                className="text-muted"
              >
                <Icon className="mdi-icon" path={mdiRefreshAuto} />
              </span>
            )}
            {!paused && (
              <AnchoredPopover
                label={t('timed_pause')}
                icon={mdiClockOutline}
                open={pauseMenuOpen}
                onToggle={() => setPauseMenuOpen((open) => !open)}
                onClose={closePauseMenu}
                triggerClass="icon-button"
                triggerContent={<Icon className="mdi-icon" path={mdiClockOutline} />}
              >
                <div className="grid gap-1 p-1.5">
                  <button
                    type="button"
                    className="button justify-start border-0 text-left text-sm"
                    disabled={!connected || !data.login.user_id || pauseBusy}
                    onClick={() => pauseForMinutes(10)}
                  >
                    {t('pause_10m')}
                  </button>
                  <button
                    type="button"
                    className="button justify-start border-0 text-left text-sm"
                    disabled={!connected || !data.login.user_id || pauseBusy}
                    onClick={() => pauseForMinutes(60)}
                  >
                    {t('pause_1h')}
                  </button>
                  <button
                    type="button"
                    className="button justify-start border-0 text-left text-sm"
                    disabled={!connected || !data.login.user_id || pauseBusy}
                    onClick={pauseUntilTomorrow}
                  >
                    {t('pause_until_tomorrow')}
                  </button>
                  <button
                    type="button"
                    className="button justify-start border-0 text-left text-sm"
                    disabled={!connected || !data.login.user_id || pauseBusy}
                    onClick={() => {
                      setPauseMenuOpen(false);
                      autosave.changeMany({ mining_paused: true, mining_paused_until: null });
                    }}
                  >
                    {t('pause_indefinitely')}
                  </button>
                </div>
              </AnchoredPopover>
            )}
            {(!paused || !schedulePaused || data.settings.mining_paused || !!timedUntil) && (
              <IconButton
                path={paused ? mdiPlay : mdiPause}
                label={t(paused ? 'resume_mining' : 'pause_mining')}
                disabled={!connected || !data.login.user_id || pauseBusy}
                aria-busy={pauseBusy}
                onClick={() =>
                  autosave.changeMany({
                    mining_paused: !paused,
                    mining_paused_until: null,
                  })
                }
              />
            )}
          </div>
        </div>
        {paused && (timedUntil || schedulePaused) && (
          <p className="muted mb-3">
            {timedUntil
              ? t('paused_until', { time: dateTime(timedUntil, true) })
              : t('paused_schedule', {
                  start: data.settings.mining_hours?.start ?? '08:00',
                  end: data.settings.mining_hours?.end ?? '22:00',
                })}
          </p>
        )}
        {!!deferredPriorityGame && !paused && !data.manual_mode.active && (
          <div className="mb-3">
            <Notice>{t('preempt_deferred_notice', { game: deferredPriorityGame })}</Notice>
          </div>
        )}
        {progress ? (
          <>
            <div className="flex items-center gap-3 md:gap-4">
              <Art
                url={reward?.benefits[0]?.image_url || campaign?.game_box_art_url}
                className="size-22"
                fit={reward?.benefits[0]?.image_url ? 'contain' : 'cover'}
              />
              <div className="min-w-0 flex-1">
                <CampaignLink
                  id="mining-drop-details"
                  className="text-lg font-semibold hover:underline"
                  to={`/campaigns?campaign=${encodeURIComponent(progress.campaign_id)}&drop=${encodeURIComponent(progress.drop_id)}`}
                >
                  {progress.drop_name}
                </CampaignLink>
                <p className="muted mt-1">
                  {progress.game_name} / {progress.campaign_name}
                </p>
                {watching && !paused && <p className="muted mt-2">{watchingLabel}</p>}
              </div>
            </div>
            <div className="mt-4 md:mt-5">
              {!paused &&
                data.mining?.state !== 'watching' &&
                data.mining?.state !== 'awaiting_progress' && (
                  <p className="muted mb-3">
                    {t(
                      data.mining && data.mining.state !== 'unknown'
                        ? `mining_state_${data.mining.state}`
                        : `eligibility_${reward?.eligibility ?? 'unknown'}`,
                    )}
                  </p>
                )}
              <ProgressBar
                current={progress.confirmed_at ? (progress.confirmed_minutes ?? 0) : 0}
                total={progress.required_minutes}
                label={progress.drop_name}
                description={progress.confirmed_at ? undefined : t('progress_unknown')}
              />
              <ProgressReadout
                progress={progress}
                campaignId={progress.campaign_id}
                dropId={progress.drop_id}
                className="mt-2"
              />
            </div>
          </>
        ) : paused ? (
          <Empty className="py-5" title={t('paused_help')} />
        ) : data.manual_mode.active ? (
          <p className="font-medium">
            {watching
              ? watchingLabel
              : t('gui.channels.waiting_for_live', {
                  channel: data.manual_mode.channel_name ?? '',
                })}
          </p>
        ) : (
          <Empty
            className="py-5"
            title={t(
              data.mining?.state === 'watching'
                ? 'progress_unknown'
                : data.mining && data.mining.state !== 'unknown'
                  ? `mining_state_${data.mining.state}`
                  : 'gui.progress.no_drop',
            )}
            detail={t(
              !data.login.user_id
                ? 'connect_help'
                : data.settings.games_to_watch.length ||
                    data.settings.auto_mine_badges ||
                    data.settings.auto_mine_emotes
                  ? 'waiting_help'
                  : 'select_games_help',
            )}
          >
            <Link
              className="button"
              to={data.login.user_id ? '/?edit=priorities' : '/settings#account'}
            >
              {data.login.user_id ? t('choose_games') : t('account')}
            </Link>
          </Empty>
        )}
      </section>
      {/* Long lists must not contribute to the page's intrinsic minimum height. */}
      <div className="grid gap-5 xl:min-h-[260px] xl:grid-cols-2 xl:flex-1 xl:[contain:size]">
        <section className="panel order-2 flex min-h-0 flex-col overflow-hidden xl:order-1">
          <div className="shrink-0 space-y-4 border-b border-divider p-4">
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
              <h2 id="channels-heading" className="section-title">
                {t('gui.channels.name')}
              </h2>
              <div className="flex items-center gap-3">
                <span className="muted tabular-nums">{channels.length}</span>
                {channelPages > 1 && (
                  <nav className="flex items-center gap-1" aria-label={t('channel_pages')}>
                    <IconButton
                      path={mdiChevronLeft}
                      label={t('gui.history.previous')}
                      disabled={channelPage === 0}
                      onClick={() => setChannelPage(channelPage - 1)}
                    />
                    <span className="muted whitespace-nowrap tabular-nums">
                      {channelPage + 1} / {channelPages}
                    </span>
                    <IconButton
                      path={mdiChevronRight}
                      label={t('gui.history.next')}
                      disabled={channelPage + 1 >= channelPages}
                      onClick={() => setChannelPage(channelPage + 1)}
                    />
                  </nav>
                )}
                <ChannelPicker open={enterChannel} onOpenChange={setEnterChannel} action={action} />
              </div>
            </div>
            <Search value={search} onChange={setSearch} label={t('search_channels')} />
          </div>
          <div
            id="channels-list"
            ref={channelList}
            data-restore-scroll
            className="scroll-list min-h-0 max-h-[440px] overflow-y-auto focus-visible:bg-field xl:max-h-none xl:flex-1"
            role="region"
            aria-labelledby="channels-heading"
            tabIndex={0}
          >
            {(action.error || data.manual_mode.error) && (
              <div className={`p-4 ${enterChannel ? 'invisible' : ''}`} aria-hidden={enterChannel}>
                <Notice error>{action.error || data.manual_mode.error}</Notice>
              </div>
            )}
            {channels.slice(channelPage * 25, (channelPage + 1) * 25).map((channel) => (
              <div className="row flex-wrap sm:flex-nowrap" key={channel.id}>
                <Art
                  url={channel.avatar_url ?? channel.game_icon}
                  className={channel.avatar_url ? 'rounded-full' : ''}
                />
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <a
                      className="font-medium hover:underline"
                      href={`https://www.twitch.tv/${encodeURIComponent(channel.login || channel.name)}`}
                      target="_blank"
                      rel="noreferrer"
                    >
                      {channel.name}
                    </a>
                    {channel.followed && (
                      <span className="rounded bg-soft px-1.5 py-0.5 text-[11px] font-medium text-muted">
                        {t('followed_channel')}
                      </span>
                    )}
                  </div>
                  <p className="muted truncate">
                    {channel.online ? (
                      <>
                        {channel.game ?? t('unknown_game')},{' '}
                        {channel.viewers?.toLocaleString() ?? '—'} {t('gui.channels.viewers')}
                      </>
                    ) : (
                      t('gui.channels.offline')
                    )}
                  </p>
                </div>
                {channel.watching ? (
                  <span className="muted">{t('watching_now')}</span>
                ) : (
                  <IconButton
                    path={mdiPlayCircleOutline}
                    label={t('watch_channel', { channel: channel.name })}
                    disabled={!connected || !data.login.user_id || action.busy}
                    onClick={() =>
                      void action.run(() =>
                        request('/api/channels/select', { channel_id: channel.id }),
                      )
                    }
                  />
                )}
              </div>
            ))}
            {!channels.length && (
              <Empty title={t(search ? 'no_matches' : 'gui.channels.no_channels')} />
            )}
          </div>
        </section>
        <section className="panel order-1 flex min-h-0 flex-col overflow-hidden xl:order-2">
          <div className="flex shrink-0 items-center justify-between border-b border-divider p-4">
            <h2 id="up-next-heading" className="section-title">
              {t('up_next')}
            </h2>
            <Link
              ref={editLink}
              className="icon-button"
              aria-label={t('edit')}
              title={t('edit')}
              to="/?edit=priorities"
            >
              <Icon className="mdi-icon" path={mdiPencil} />
            </Link>
          </div>
          <div
            id="up-next-list"
            data-restore-scroll
            className="scroll-list min-h-0 max-h-[440px] scroll-pt-20 overflow-y-auto focus-visible:bg-field xl:max-h-none xl:flex-1"
            role="region"
            aria-labelledby="up-next-heading"
            tabIndex={0}
          >
            <UpNext games={data.wanted_items} disclosure={upNext} />
          </div>
        </section>
      </div>
    </div>
  );
}
