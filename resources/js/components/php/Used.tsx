import { Button } from '@/components/Button';
import { Banner } from '@/components/FormAlert';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { phpCap, phpHelp, phpHit, phpMost, phpRaised, sayPhp, type PhpNumber } from '@/lib/phpValues';
import type { PhpSettings, PhpUsed, PhpValues, SiteDetail } from '@/types/models';

/** What the colours of the lines mean. */
export function UsedLegend({ used }: { used: PhpUsed }) {
    return (
        <span className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11.5px] leading-4 text-fg-muted">
            <span className="flex items-center gap-1.5 whitespace-nowrap">
                <i aria-hidden="true" className="h-2 w-3 rounded-[2px] bg-cell-ok" />
                <span>
                    most since <Time at={used.since} mode="day" />
                </span>
            </span>
            <span className="flex items-center gap-1.5 whitespace-nowrap">
                <i aria-hidden="true" className="h-3 w-1 bg-fg" />
                limit
            </span>
        </span>
    );
}

const amount = (value: number) => (value > 0 && value < 0.1 ? 'under 0.1' : formatNumber(value, value < 10 ? 1 : 0));

/** "3 requests", or "Requests" and "Some requests" when nobody knows how many. */
const times = (count: number | undefined, thing: string, some = '') => {
    if (count !== undefined) return plural(count, thing);
    return some ? `${some} ${thing}s` : `${thing[0].toUpperCase()}${thing.slice(1)}s`;
};

/** What happened, in the words of one value: "62 of 128 MB, largest page yesterday". Null when nothing is known. */
export function UsedWords({ of, value, values }: { of: PhpNumber; value: number; values: PhpValues }) {
    const { used } = values;
    if (!used) return null;
    const hit = phpHit(values, of);
    const most = phpMost(used, of);
    const stopped = hit && of !== 'processes';
    if (of === 'memory' && most && most.value > value && !hit) {
        return (
            <span>
                <b className="nums font-medium text-fg-2">{sayPhp(of, Math.ceil(most.value))}</b> for the largest page,{' '}
                <Time at={most.at} />
            </span>
        );
    }
    const shown = most && (
        <>
            <b className="nums font-medium text-fg-2">{of === 'processes' ? most.value : amount(most.value)}</b> of{' '}
            <span className="nums">{sayPhp(of, value)}</span>
        </>
    );
    if (hit) {
        return (
            <span className={stopped ? 'text-danger-fg' : 'text-attention-fg'}>
                {
                    {
                        memory: `${times(hit.count, 'request', 'Some')} needed more`,
                        seconds: `${times(hit.count, 'request', 'Some')} took too long`,
                        upload: '',
                        fields: `${times(hit.count, 'form', 'Some')} lost fields`,
                        processes: 'All were busy at once',
                    }[of]
                }
                , last <Time at={hit.last} />
            </span>
        );
    }
    if (!shown) return null;
    return (
        <span>
            {shown}{' '}
            {of === 'processes' ? (
                <>
                    busy at once, <Time at={most.at} />
                </>
            ) : of === 'seconds' && used.slowest ? (
                <>of work. The slowest took {seconds(used.slowest.most)} with waiting.</>
            ) : (
                <>
                    {of === 'memory' ? 'for the largest page' : 'for the largest one'}, <Time at={most.at} />
                </>
            )}
        </span>
    );
}

const seconds = (ms: number) => `${amount(ms / 1000)}\u00A0s`;

const words = ({ memory, max_memory, processes, ...others }: PhpSettings) =>
    [
        max_memory && max_memory !== memory && sayPhp('memory', max_memory),
        memory && sayPhp('memory', memory),
        processes && plural(processes, 'process', 'processes'),
        others.seconds && sayPhp('seconds', others.seconds),
        others.fields && sayPhp('fields', others.fields),
    ]
        .filter(Boolean)
        .join(' and ');

/** The worst first. */
const LIMITS = ['memory', 'seconds', 'fields', 'processes'] as const;

/** Only the worst limit that visitors ran into since the values changed. The others have their colour in their rows. */
export function LimitNews({
    site,
    values,
    draft,
    set,
}: {
    site: SiteDetail;
    values: PhpValues;
    draft: PhpSettings;
    /** Null for somebody who cannot change them. */
    set: ((values: PhpSettings) => void) | null;
}) {
    const of = LIMITS.find((key) => phpHit(values, key));
    const hit = of && phpHit(values, of);
    if (!of || !hit) return <Raised values={values} draft={draft} set={set} />;
    const now = values.chosen[of] ?? values.usual[of] ?? 0;
    const help = phpHelp(values, draft, of);
    const waits = (draft[of] ?? 0) > now;
    const many = hit.count !== 1;
    const since = hit.count === undefined ? ' since the values changed' : '';
    return (
        <Banner
            tone={of === 'memory' || of === 'seconds' ? 'danger' : 'warning'}
            title={
                {
                    memory: `${times(hit.count, 'request')} ran out of memory${since}`,
                    seconds: `${times(hit.count, 'request')} took too long${since}, and PHP stopped ${many ? 'them' : 'it'}`,
                    fields: `${times(hit.count, 'form')} had more fields than PHP reads${since}`,
                    processes: `All ${now} processes were busy at once`,
                }[of]
            }
            actions={
                <span className="flex flex-wrap justify-end gap-2">
                    {of !== 'processes' && (
                        <Button variant="default" href={`/sites/${site.id}/logs`}>
                            See the log
                        </Button>
                    )}
                    {set && help && !waits && (
                        <Button variant="primary" onClick={() => set(help)}>
                            Set to {words(help)}
                        </Button>
                    )}
                </span>
            }
        >
            {
                {
                    memory: `${many ? 'Each' : 'It'} needed more than ${sayPhp(of, now)}, and the visitor got an error page.`,
                    seconds: `${many ? 'Each' : 'It'} worked for more than ${sayPhp(of, now)}, and the visitor got an error page.`,
                    fields: 'The app never saw the rest, and the visitor got no error.',
                    processes:
                        'Who comes in such a moment has to wait. With more processes, more visitors get their page at once.',
                }[of]
            }{' '}
            Last <Time at={hit.last} />.
            {waits
                ? ' Save the new value to use it.'
                : help?.memory && help.processes
                  ? ` ${words(help)} fit this server, and no more than ${values.used?.processes?.most} were ever busy at once.`
                  : help === null
                    ? {
                          memory: ' More does not fit this server. The log says which page needs it.',
                          processes: ' More do not fit this server, unless each may use less memory.',
                          seconds: ' A higher limit will not help. The log says which page it is.',
                          fields: ' A higher limit will not help.',
                      }[of]
                    : ''}
        </Banner>
    );
}

/** The app gives its pages more memory than the limit says. From PHP 8.5 a second limit can end that. */
function Raised({
    values,
    draft,
    set,
}: {
    values: PhpValues;
    draft: PhpSettings;
    set: ((values: PhpSettings) => void) | null;
}) {
    const raised = phpRaised(values);
    if (!raised || values.max_memory_since || values.chosen.max_memory) return null;
    const cap = phpCap(values, draft);
    const waits = Boolean(draft.max_memory);
    const busy = values.used?.processes?.most;
    return (
        <Banner
            tone="info"
            title={`The app gave a page ${sayPhp('memory', Math.ceil(raised.value))}`}
            actions={
                set &&
                cap &&
                !waits && (
                    <Button variant="default" onClick={() => set(cap)}>
                        Set to {words(cap)}
                    </Button>
                )
            }
        >
            Each page has {sayPhp('memory', values.chosen.memory ?? values.usual.memory)}, but the app raised that for
            itself <Time at={raised.at} />.
            {waits
                ? ' Save the new value to use it.'
                : !cap
                  ? ` A limit with room for that page does not fit this server${busy ? ` while ${plural(busy, 'process is', 'processes are')} busy at once` : ''}.`
                  : ' A limit protects the server. A page that asks for more than the limit can get an error.'}
        </Banner>
    );
}

/** That all is well, when it is. `LimitNews` says what is not, and the rows have the numbers. */
export function UsedWell({ values, className }: { values: PhpValues; className?: string }) {
    const { used, changed_at } = values;
    if (!used?.requests || LIMITS.some((key) => phpHit(values, key))) return null;
    if (used.log_unread_since) {
        return (
            <span className={cn('block', className)}>
                Sokmo could not read the log of this server since <Time at={used.log_unread_since} mode="datetime" />.
            </span>
        );
    }
    const later = (one: string | undefined, other: string) => !!one && Date.parse(one) > Date.parse(other);
    // Nothing is known about new values before the log was read again.
    if (changed_at && !later(used.log_read_at, changed_at)) return null;
    const changed = changed_at && later(changed_at, used.since) ? changed_at : null;
    // The server could not count from the change on.
    if (used.failures_since && later(used.failures_since, changed ?? used.since)) {
        return (
            <span className={cn('block', className)}>
                No request ran out of memory or time since <Time at={used.failures_since} />.
            </span>
        );
    }
    // What happened before the values changed says nothing about them.
    if (changed) {
        return (
            <span className={cn('block', className)}>
                No request ran out of memory or time since the values changed <Time at={changed} />.
            </span>
        );
    }
    return (
        <span className={cn('block', className)}>
            {used.requests === 1 ? 'No request' : `None of the ${formatNumber(used.requests)} requests`} since{' '}
            <Time at={used.since} mode="day" /> ran out of memory or time.
        </span>
    );
}

/** The part of a line that was really used. */
export function UsedPart({ width, stopped }: { width: string; stopped: boolean }) {
    return (
        <i
            className={cn('php-follow absolute inset-y-0 left-0', stopped ? 'bg-cell-bad' : 'bg-cell-ok')}
            style={{ width }}
        />
    );
}
