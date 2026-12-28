import { ArrowRight } from '@/components/icons';
import { cn } from '@/lib/cn';
import { asLines, secretWord, whyWords } from '@/lib/redis';
import type { RedisSetting, RedisWrote } from '@/types/redis';

/** The settings that Sokmo writes, each with what stood there before. */
export function Lines({ lines, done = false }: { lines: Array<RedisSetting | RedisWrote>; done?: boolean }) {
    const [before, after] = done ? ['Before', 'Now'] : ['Now', 'New'];
    return (
        <ul className="divide-y divide-line-muted rounded-lg border border-line bg-sunken">
            {asLines(lines).map(({ key, was, hidden, value, valueHidden, why }) => (
                <li key={key} className="grid min-w-0 gap-1 px-3 py-2.5 text-[12px] leading-[18px]">
                    <code className="font-medium text-fg [overflow-wrap:anywhere]">{key}</code>
                    <dl className="flex min-w-0 flex-wrap items-baseline gap-x-2">
                        <Value name={before} value={hidden ? secretWord(key) : was} none="Not set" />
                        <ArrowRight size={12} aria-hidden="true" className="shrink-0 self-center text-fg-subtle" />
                        <Value name={after} value={valueHidden ? secretWord(key) : value} none="Taken out" strong />
                    </dl>
                    {why && <p className="text-pretty text-fg-muted">{whyWords[why]}</p>}
                </li>
            ))}
        </ul>
    );
}

function Value({ name, value, none, strong }: { name: string; value: string | null; none: string; strong?: boolean }) {
    return (
        <div className="min-w-0">
            <dt className="sr-only">{name}</dt>
            <dd className={cn('[overflow-wrap:anywhere]', strong ? 'text-fg' : 'text-fg-muted')}>
                {value === null ? none : <code>{value === '' ? '“”' : value}</code>}
            </dd>
        </div>
    );
}
