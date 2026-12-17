import { useMemo, useState } from 'react';
import { Boxes, Search } from 'lucide-react';
import { usePreferences } from '../../components/Preferences';
import { Badge, ErrorNotice, Loading } from '../../components/UI';
import { Collapse } from '../../components/Collapse';
import { ModelPages } from '../../components/ModelPages';
import { sanitize, rate } from '../../lib/format';
import type { ModelCatalogue as Catalogue, ModelPrice } from '../../lib/types';
import type { Translator } from '../../i18n';

function contextLabel(value: number | null): string | null {
  if (!value) return null;
  return value >= 1000 ? `${Math.round(value / 1000)}k` : String(value);
}

/** The tooltip: every bucket the source prices, plus where the price came from. */
function priceTitle(price: ModelPrice, t: Translator): string {
  const lines = [t(price.source === 'catalogue' ? 'priceSourceCatalogue' : 'priceSourceSnapshot')];
  lines.push(t('priceDetail', {
    input: rate(price.input), output: rate(price.output),
    read: rate(price.cache_read), write: rate(price.cache_write),
  }));
  if (price.over_200k) {
    lines.push(t('priceOver200k', {
      input: rate(price.over_200k.input), output: rate(price.over_200k.output),
    }));
  }
  return lines.join('\n');
}

/**
 * The read-only model directory: every connection and the models it lists.
 *
 * It is a separate tab from the groups because it answers a different question
 * ("what can this connection serve?") and used to be a third copy of the
 * connection list at the bottom of the group page.
 */
export function ModelCatalogue({ catalogue, pending, error, retry }: {
  catalogue: Catalogue | undefined;
  pending: boolean;
  error: unknown;
  retry: () => void;
}) {
  const { t } = usePreferences();
  const [query, setQuery] = useState('');
  const [onlyGrouped, setOnlyGrouped] = useState(false);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const needle = query.trim().toLocaleLowerCase();

  const sources = useMemo(() => {
    return (catalogue?.connections ?? []).map(connection => {
      const connectionMatches = [
        connection.display_name, connection.provider_id,
      ].join(' ').toLocaleLowerCase().includes(needle);
      const models = connection.models.filter(model => {
        if (onlyGrouped && !model.in_groups.length) return false;
        if (!needle || connectionMatches) return true;
        return [
          model.model, model.display_name ?? '', model.owned_by ?? '',
          ...model.in_groups.map(group => group.name),
        ].join(' ').toLocaleLowerCase().includes(needle);
      });
      return { connection, models };
    }).filter(source => source.models.length > 0 || (!needle && !onlyGrouped));
  }, [catalogue, needle, onlyGrouped]);

  const totalModels = sources.reduce((sum, source) => sum + source.models.length, 0);

  if (pending) return <Loading />;
  if (error) return <ErrorNotice error={error} retry={retry} />;

  return <section className="panel model-catalogue" data-testid="model-catalogue">
    <div className="section-heading">
      <div>
        <h2><Boxes size={18} />{t('catalogueTitle')}</h2>
        <p className="hint">{t('catalogueHint')}</p>
      </div>
    </div>
    <div className="catalogue-bar">
      <label className="search-field discover-search">
        <Search size={16} />
        <input value={query} onChange={event => setQuery(event.target.value)}
          placeholder={t('catalogueSearch')} aria-label={t('catalogueSearch')}
          data-testid="catalogue-search" />
      </label>
      <label className="catalogue-filter">
        <input type="checkbox" checked={onlyGrouped}
          onChange={event => setOnlyGrouped(event.target.checked)} />
        <span>{t('catalogueOnlyGrouped')}</span>
      </label>
      <span className="hint">{t('catalogueCount', { sources: sources.length, models: totalModels })}</span>
    </div>
    {!sources.length
      ? <p className="hint" data-testid="catalogue-empty">{needle || onlyGrouped ? t('catalogueEmptyFilter') : t('catalogueEmpty')}</p>
      : <div className="catalogue-sources">{sources.map(({ connection, models }) => {
        const isOpen = expanded.has(connection.id) || !!needle || onlyGrouped;
        return <section className="catalogue-source" key={connection.id}
          data-testid={`catalogue-source-${connection.id}`}>
          <button type="button" className="catalogue-source-head" aria-expanded={isOpen}
            onClick={() => setExpanded(current => {
              const next = new Set(current);
              if (next.has(connection.id)) next.delete(connection.id);
              else next.add(connection.id);
              return next;
            })}>
            <span className={isOpen ? 'category-chevron open' : 'category-chevron'} aria-hidden="true">▸</span>
            <strong>{sanitize(connection.display_name)}</strong>
            <span className="hint"><code>{sanitize(connection.provider_id)}</code></span>
            {!connection.enabled && <Badge tone="neutral">{t('providerStatusDisabled')}</Badge>}
            <span className="hint">{t('catalogueSourceModels', { count: models.length })}</span>
          </button>
          <Collapse open={isOpen} testId={`catalogue-body-${connection.id}`}>
            <ModelPages key={JSON.stringify([needle, onlyGrouped])} rows={models}>{page => <div className="catalogue-models">
              {page.map(model => <div className="catalogue-model" key={model.model}
                data-testid={`catalogue-model-${model.model}`}>
                <code className="catalogue-model-id">{sanitize(model.model)}</code>
                {model.display_name && <span className="hint">{sanitize(model.display_name)}</span>}
                {model.free && <Badge tone="good">{t('catalogueFree')}</Badge>}
                {model.status === 'deprecated' && <Badge tone="warning">{t('catalogueDeprecated')}</Badge>}
                {contextLabel(model.context_window) && <span className="hint">
                  {t('catalogueContext', { value: contextLabel(model.context_window)! })}
                </span>}
                {model.price && <span className="model-price" data-testid={`model-price-${model.model}`}
                  title={priceTitle(model.price, t)}>
                  {t('modelPrice', {
                    input: `$${rate(model.price.input)}`,
                    output: model.price.output == null ? '—' : `$${rate(model.price.output)}`,
                  })}
                </span>}
                {model.in_groups.length > 0 && <span className="catalogue-groups">
                  {model.in_groups.map(group => <span className="catalogue-chip" key={group.name}>
                    {group.name} #{group.position + 1}
                  </span>)}
                </span>}
              </div>)}
            </div>}</ModelPages>
          </Collapse>
        </section>;
      })}</div>}
  </section>;
}
