import { useEffect, useRef, useState } from 'react';
import { Icon } from '@mdi/react';
import { CampaignLink } from '../campaigns/CampaignLink';
import { useSearchParams } from 'react-router';
import {
  mdiArrowDown,
  mdiFilterOutline,
  mdiFilterOffOutline,
  mdiAlertCircleOutline,
  mdiDockRight,
  mdiCheck,
  mdiInformationOutline,
} from '@mdi/js';
import { useMiner } from '../../app/MinerProvider';
import { plainText, useT } from '../../shared/lib/i18n';
import { IconButton, Empty, Search, dateTime } from '../../shared/ui/index';

export default function Activity() {
  const { data } = useMiner();
  const t = useT();
  const [params, setParams] = useSearchParams();
  const categories = ['all', 'mining', 'claims', 'inventory', 'account', 'connection'];
  const severities = ['all', 'info', 'warning', 'error'];
  const search = params.get('q') ?? '';
  const category = categories.find((value) => value === params.get('category')) ?? 'all';
  const severity = severities.find((value) => value === params.get('severity')) ?? 'all';
  function filter(key: string, value: string) {
    const next = new URLSearchParams(params);
    value && (key === 'q' || value !== 'all') ? next.set(key, value) : next.delete(key);
    setParams(next, { replace: true });
  }
  function clearFilters() {
    const next = new URLSearchParams(params);
    for (const key of ['q', 'category', 'severity']) next.delete(key);
    setParams(next, { replace: true });
  }
  const activeFilters = [
    category !== 'all' ? t(`activity_${category}`) : null,
    severity !== 'all' ? t(`activity_${severity}`) : null,
    search ? `${t('search_activity')}: ${search}` : null,
  ].filter(Boolean);
  const [following, setFollowing] = useState(true);
  const ref = useRef<HTMLDivElement>(null);
  const events = (data?.activity ?? []).filter(
    (event) =>
      (category === 'all' || category === event.category) &&
      (severity === 'all' || severity === event.severity) &&
      event.message.toLocaleLowerCase().includes(search.toLocaleLowerCase()),
  );
  useEffect(() => {
    if (following && ref.current) ref.current.scrollTop = ref.current.scrollHeight;
  }, [data?.activity, search, category, severity, following]);
  return (
    <div className="activity-workspace">
      <header className="flex items-center gap-3">
        <h1 className="text-[22px] font-semibold">{t('activity')}</h1>
      </header>
      <div className="flex gap-2">
        <div className="min-w-0 flex-1">
          <Search
            value={search}
            onChange={(value) => filter('q', value)}
            label={t('search_activity')}
          />
        </div>
        <div
          className={`icon-button${category !== 'all' ? ' text-accent' : ''}`}
          title={`${t('activity_category')}: ${t(`activity_${category}`)}`}
        >
          <Icon path={mdiFilterOutline} className="mdi-icon pointer-events-none" />
          <select
            className="icon-select absolute inset-0 size-full opacity-0"
            aria-label={t('activity_category')}
            value={category}
            onChange={(event) => filter('category', event.target.value)}
          >
            {categories.map((value) => (
              <option key={value} value={value}>
                {t(`activity_${value}`)}
              </option>
            ))}
          </select>
        </div>
        <div
          className={`icon-button${severity !== 'all' ? ' text-accent' : ''}`}
          title={`${t('activity_severity')}: ${t(`activity_${severity}`)}`}
        >
          <Icon path={mdiAlertCircleOutline} className="mdi-icon pointer-events-none" />
          <select
            className="icon-select absolute inset-0 size-full opacity-0"
            aria-label={t('activity_severity')}
            value={severity}
            onChange={(event) => filter('severity', event.target.value)}
          >
            {severities.map((value) => (
              <option key={value} value={value}>
                {t(`activity_${value}`)}
              </option>
            ))}
          </select>
        </div>
        <IconButton
          path={mdiArrowDown}
          label={t('follow_activity')}
          aria-pressed={following}
          onClick={() => setFollowing(true)}
        />
      </div>
      {!!activeFilters.length && (
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted">
          <span className="muted">
            {t('gui.redesign.filters')}: {activeFilters.join(' · ')}
          </span>
          <button
            type="button"
            className="button min-h-6 px-2 py-0.5 text-xs"
            onClick={clearFilters}
          >
            <Icon path={mdiFilterOffOutline} className="mdi-icon size-3.5" />
            {t('clear_filters')}
          </button>
        </div>
      )}
      <div
        ref={ref}
        id="activity-list"
        data-restore-scroll
        tabIndex={0}
        aria-label={t('activity')}
        className="panel activity-list overflow-y-auto"
        onScroll={(event) => {
          const element = event.currentTarget;
          setFollowing(element.scrollHeight - element.scrollTop - element.clientHeight < 40);
        }}
      >
        {events.map((event) => (
          <article key={event.id} className="activity-row">
            <time
              className="text-xs tabular-nums text-muted"
              dateTime={event.last_at}
              title={dateTime(event.last_at)}
            >
              {new Date(event.last_at).toLocaleTimeString([], {
                hour: '2-digit',
                minute: '2-digit',
                second: '2-digit',
                hourCycle: 'h23',
              })}
            </time>
            <Icon
              className="mdi-icon text-muted"
              path={
                event.recovered
                  ? mdiCheck
                  : event.severity === 'info'
                    ? mdiInformationOutline
                    : mdiAlertCircleOutline
              }
              title={t(event.recovered ? 'activity_recovered' : `activity_${event.severity}`)}
            />
            <div className="min-w-0 flex-1">
              <p className="text-[13px] text-soft">{plainText(event.message)}</p>
              {event.recovered && <p className="muted mt-1 text-xs">{t('activity_recovered')}</p>}
            </div>
            {event.count > 1 && (
              <span
                className="muted text-xs tabular-nums"
                title={t('activity_repeated', {
                  count: event.count,
                  first: dateTime(event.first_at),
                  last: dateTime(event.last_at),
                })}
              >
                ×{event.count}
              </span>
            )}
            {event.campaign_id && (
              <CampaignLink
                id={`activity-campaign-${event.id}`}
                className="icon-button"
                aria-label={t('campaign_details')}
                title={t('campaign_details')}
                to={`/campaigns?campaign=${encodeURIComponent(event.campaign_id)}${event.drop_id ? `&drop=${encodeURIComponent(event.drop_id)}` : ''}`}
              >
                <Icon path={mdiDockRight} className="mdi-icon" />
              </CampaignLink>
            )}
          </article>
        ))}
        {!events.length && (
          <Empty title={t(data?.activity.length ? 'no_activity' : 'activity_empty')} />
        )}
      </div>
    </div>
  );
}
