import { Link } from '@inertiajs/react';

import { usePointTip } from '@/components/charts/usePointTip';
import { useChangedKeys } from '@/hooks/useChanges';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import { siteStates, totalOf } from '@/lib/overview';
import type { MapServer } from '@/types/pages';

/**
 * One small mark for each site of a server, the worst first. They share the line, from 14px down to 4px
 * each, and go on with the next line when that is not enough. One tab stop; the arrow keys move inside.
 */
export function SiteMarks({ server }: { server: MapServer }) {
    const { show, hide, tip } = usePointTip();
    const { states, sites } = server;
    const changed = useChangedKeys(Object.fromEntries(sites.map((site) => [site.id, site.state])));
    const { row, item } = useRovingFocus(sites[0]?.id ?? '');
    const left = totalOf(states) - sites.length;
    if (sites.length === 0) return null;
    const counts = siteStates.filter((state) => states[state] > 0).map((state) => `${states[state]} ${state}`);

    return (
        <div
            role="group"
            aria-label={`Sites on ${server.name}: ${counts.join(', ')}. The arrow keys move, Enter opens.`}
            className="flex min-w-0 flex-wrap items-center gap-0.5"
            onPointerLeave={hide}
            {...row}
        >
            {sites.map(({ id, name, state }) => {
                const { onFocus, ...roving } = item(id);
                return (
                    <Link
                        key={id}
                        href={`/sites/${id}`}
                        aria-label={`${name}, ${state}`}
                        {...roving}
                        style={{ width: `clamp(4px, calc(100% / ${sites.length} - 2px), 14px)` }}
                        data-state={state === 'up' ? undefined : state}
                        className={cn(
                            'ui-mark z-10 min-h-0! min-w-0! shrink-0 rounded-[2px] hover:brightness-125 pointer-coarse:pointer-events-none',
                            changed.has(id) && 'ui-changed',
                        )}
                        onPointerEnter={(event) =>
                            event.pointerType !== 'touch' && show(event.currentTarget, name, state)
                        }
                        onFocus={(event) => {
                            onFocus();
                            if (event.currentTarget.matches(':focus-visible')) show(event.currentTarget, name, state);
                        }}
                        onBlur={hide}
                    />
                );
            })}
            {left > 0 && <span className="text-[11px] leading-3.5 text-fg-muted">+{formatNumber(left)}</span>}
            {tip}
        </div>
    );
}
