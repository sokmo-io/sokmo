import { CopyButton } from '@/components/Actions';
import { Skeleton } from '@/components/Skeleton';
import { cn } from '@/lib/cn';
import type { DnsRecord } from '@/lib/statusDomain';

/** Letters of a name and its value that fit beside each other, with their labels and buttons. */
const ONE_LINE = 36;

/** The three fields of a DNS form. The type is chosen from a list there, so only the others can be copied. */
export function DnsRecordFields({ record }: { record?: DnsRecord }) {
    const fits = !record || record.name.length + record.value.length <= ONE_LINE;
    return (
        <div className="@container">
            <dl
                className={cn(
                    'flex flex-col divide-y divide-line rounded-md border border-line bg-sunken',
                    fits && '@2xl:flex-row @2xl:divide-x @2xl:divide-y-0',
                )}
            >
                {(['type', 'name', 'value'] as const).map((part) => (
                    <div
                        key={part}
                        className={cn(
                            'flex min-h-10 min-w-0 items-center gap-3 px-3 py-1.5',
                            fits && (part === 'type' ? '@2xl:w-28' : '@2xl:flex-auto'),
                        )}
                    >
                        <dt
                            className={cn(
                                'w-10 shrink-0 text-[11.5px] text-fg-muted capitalize',
                                fits && '@2xl:w-auto',
                            )}
                        >
                            {part}
                        </dt>
                        <dd className="min-w-0 flex-1 font-mono text-[12px] text-fg [overflow-wrap:anywhere]">
                            {record ? record[part] : <Skeleton className="w-28" />}
                        </dd>
                        {part !== 'type' && record && (
                            <CopyButton
                                size="sm"
                                value={record[part]}
                                aria-label={`Copy the ${part} of the ${record.type} record for ${record.name}`}
                                // Only the icon in a narrow card, so an address stays on one line.
                                className="@max-[17rem]:[&_.trim-text]:hidden"
                            />
                        )}
                    </div>
                ))}
            </dl>
        </div>
    );
}
