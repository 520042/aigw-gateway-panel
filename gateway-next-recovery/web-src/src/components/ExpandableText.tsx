import { useEffect, useRef, useState, type CSSProperties } from 'react';
import { ChevronDown, ChevronUp } from 'lucide-react';
import { usePreferences } from './Preferences';

/**
 * A line-clamped paragraph with an explicit expand/collapse control.
 *
 * A plugin's description is written by its author and can be a full changelog;
 * letting it set the card's height made one card 500px tall and every card in
 * its row match it. The summary is clamped to a fixed number of lines, and the
 * chevron only appears when the text really overflows. Expanding is the
 * operator's choice, so the card is allowed to grow then.
 */
export function ExpandableText({
  text, lines = 3, className = 'entity-summary', testId,
}: {
  text: string;
  lines?: number;
  className?: string;
  testId?: string;
}) {
  const { t } = usePreferences();
  const ref = useRef<HTMLParagraphElement | null>(null);
  const [expanded, setExpanded] = useState(false);
  const [overflowing, setOverflowing] = useState(false);

  useEffect(() => {
    if (expanded) return;
    const node = ref.current;
    if (!node) return;
    const measure = () => setOverflowing(node.scrollHeight > node.clientHeight + 1);
    measure();
    // jsdom (tests) has no ResizeObserver; measurement is a visual affordance,
    // so its absence must not break rendering.
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, [text, lines, expanded]);

  const label = t(expanded ? 'summaryCollapse' : 'summaryExpand');

  return <div className="expandable-text">
    <p ref={ref} data-testid={testId}
      className={`${className} ${expanded ? 'expanded' : 'clamped'}`}
      style={expanded ? undefined : {
        WebkitLineClamp: lines,
        // Reserve the clamped height so a one-line summary does not make its
        // card shorter than the next one in the same row.
        minHeight: `calc(1.5em * ${lines})`,
      } as CSSProperties}>
      {text}
    </p>
    {overflowing && <button type="button" className="expandable-text-toggle"
      aria-expanded={expanded} aria-label={label} title={label}
      onClick={() => setExpanded(current => !current)}>
      {expanded ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
    </button>}
  </div>;
}
