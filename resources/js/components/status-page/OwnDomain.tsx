import type { ReactNode } from 'react';

import { CopyButton } from '@/components/Actions';
import { CertificateTimes, certificateText } from '@/components/CertificateReason';
import { Skeleton } from '@/components/Skeleton';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { useNow } from '@/hooks/useNow';
import { formatList } from '@/lib/format';
import type { Tone } from '@/lib/status';
import { recordsFor, type DnsRecord } from '@/lib/statusDomain';
import type { CertificateReason, DnsTarget, StatusPageDomain } from '@/types/models';

/** How long the first certificate can take before something is probably wrong. */
const HTTPS_TAKES = 10 * 60_000;

interface DomainStepsProps {
    domain: string;
    /** `undefined` while it loads. */
    record: DnsTarget | null | undefined;
    /** The last step, about what happens next. */
    children: ReactNode;
}

/** How to point a domain at the panel, for somebody who never did it. */
export function DomainSteps({ domain, record, children }: DomainStepsProps) {
    const records = record ? recordsFor(domain, record) : [];
    const short = records[0]?.name ?? '';
    return (
        <ol className="flex list-none flex-col gap-3.5 text-[12.5px] leading-relaxed text-fg-2 motion-safe:animate-fade-in">
            <Step number={1}>
                Open the DNS settings of the domain. They are usually at the company where you bought it.
            </Step>
            <Step number={2}>
                {record && records.length === 0 ? (
                    <>
                        The panel does not know its own public address, so it cannot show the record. Set{' '}
                        <code className="text-fg">SOKMO_PANEL_IP</code> on the panel’s server.
                    </>
                ) : (
                    <>
                        {records.length > 1 ? 'Add these records. They tell' : 'Add this record. It tells'} browsers
                        that <strong className="font-medium text-fg">{domain}</strong> is here. Records for other names
                        stay as they are.
                        <div className="mt-2 flex flex-col gap-2">
                            {records.length > 0 ? (
                                records.map((one) => <Record key={one.type + one.value} record={one} />)
                            ) : (
                                <Record />
                            )}
                        </div>
                        {short && (
                            <p className="prose-width mt-2 text-[11.5px] leading-normal text-fg-muted">
                                {short === '@'
                                    ? '“@” means the domain itself. Some companies want the field empty instead.'
                                    : `Some companies want the whole name, ${domain}, instead of “${short}”.`}
                            </p>
                        )}
                    </>
                )}
            </Step>
            <Step number={3}>{children}</Step>
        </ol>
    );
}

function Step({ number, children }: { number: number; children: ReactNode }) {
    return (
        <li className="flex gap-2.5">
            <span
                aria-hidden="true"
                className="mt-px flex size-[18px] shrink-0 items-center justify-center rounded-full border border-line-strong text-[11px] text-fg-muted tabular-nums"
            >
                {number}
            </span>
            <div className="min-w-0 flex-1 [overflow-wrap:anywhere]">{children}</div>
        </li>
    );
}

function Record({ record }: { record?: DnsRecord }) {
    return (
        <dl className="@container flex flex-col divide-y divide-line rounded-md border border-line bg-sunken">
            {(['type', 'name', 'value'] as const).map((part) => (
                <div key={part} className="flex min-h-10 items-center gap-3 px-3 py-1.5">
                    <dt className="w-10 shrink-0 text-[11.5px] text-fg-muted capitalize">{part}</dt>
                    <dd className="min-w-0 flex-1 font-mono text-[12px] text-fg">
                        {record ? record[part] : <Skeleton className="w-28" />}
                    </dd>
                    {part !== 'type' && record && (
                        <CopyButton
                            size="sm"
                            value={record[part]}
                            aria-label={`Copy the ${part}`}
                            // Only the icon in a narrow card, so an address stays on one line.
                            className="@max-[17rem]:[&_.trim-text]:hidden"
                        />
                    )}
                </div>
            ))}
        </dl>
    );
}

/** What the panel sees of the domain now, and what to do about it. */
export function DomainStatus({
    domain,
    published,
    record,
    children,
}: {
    domain: StatusPageDomain;
    published: boolean;
    /** Tells which of the addresses are not this panel. */
    record?: DnsTarget | null;
    children?: ReactNode;
}) {
    const now = useNow(30_000);
    const { tone, title, text, reason } = describe(domain, published, now, record?.wrong);
    return (
        <div className="flex flex-col gap-2">
            <div role="status" className="flex items-start gap-2">
                <StatusMark tone={tone} className="mt-[5px]" />
                <div className="flex min-w-0 flex-col gap-0.5 text-[12.5px] leading-relaxed [overflow-wrap:anywhere]">
                    <p className="font-medium text-fg">{title}</p>
                    <p className="prose-width text-fg-muted">{text}</p>
                    {reason && <CertificateTimes reason={reason} className="text-[12px] text-fg-muted" />}
                </div>
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2 pl-[18px] text-[11.5px] text-fg-muted">
                {children}
                {domain.checked_at && <Time at={domain.checked_at} prefix="Checked " />}
            </div>
        </div>
    );
}

function describe(
    { name, state, addresses, checked_at, https_since, unanswered, live, certificate }: StatusPageDomain,
    published: boolean,
    now: number,
    wrong: string[] = [],
): { tone: Tone; title: string; text: string; reason?: CertificateReason } {
    switch (state) {
        case 'waiting':
            return checked_at
                ? { tone: 'neutral', title: 'No answer from the DNS', text: 'The panel tries again by itself.' }
                : { tone: 'info', title: 'Looking it up', text: 'This takes a few seconds.' };
        case 'missing':
            return {
                tone: 'neutral',
                title: 'Not found yet',
                text: `There is no record for ${name}. After you add it, it can take a few minutes until the panel sees it.`,
            };
        case 'elsewhere': {
            const known = addresses.filter((address) => wrong.includes(address));
            const old = known.length > 0 ? known : addresses;
            const text =
                old.length === 1
                    ? `The ${old[0].includes(':') ? 'AAAA' : 'A'} record of ${name} leads to ${old[0]}. Change or remove it.`
                    : `${name} leads to ${formatList(old)}. Change or remove the old records.`;
            return {
                tone: 'warn',
                title: 'Points somewhere else',
                // A proxy answers with its own addresses only.
                text:
                    old.length === addresses.length
                        ? `${text} If your DNS company offers a proxy for the record, turn the proxy off.`
                        : text,
            };
        }
        case 'proxied':
            return {
                tone: 'warn',
                title: 'Behind a proxy',
                text: 'The record leads to a proxy that hides this panel, so HTTPS cannot be set up. Turn the proxy off for this record, often called “DNS only”.',
            };
        case 'ready':
            if (live) {
                return { tone: 'ok', title: 'Ready', text: `Visitors see the page at https://${name}.` };
            }
            if (!published) {
                return { tone: 'ok', title: 'The record is right', text: 'HTTPS is set up when you publish the page.' };
            }
            if (unanswered) {
                return {
                    tone: 'warn',
                    title: 'No answer from the DNS',
                    text: `The DNS of ${name} does not answer, so visitors see the page at the panel’s address. The panel tries again by itself.`,
                };
            }
            if (certificate) {
                return {
                    ...(certificate.waits
                        ? { tone: 'info', title: 'The record is right' }
                        : { tone: 'warn', title: certificate.expired ? 'Certificate expired' : 'No certificate yet' }),
                    text: certificateText(certificate),
                    reason: certificate,
                };
            }
            return https_since && now - Date.parse(https_since) > HTTPS_TAKES
                ? {
                      tone: 'warn',
                      title: 'HTTPS does not work yet',
                      text: `The record is right, but https://${name} does not show the page. Check that ports 80 and 443 of the panel’s server are open. With your own web server in front, add the domain and its certificate there.`,
                  }
                : {
                      tone: 'info',
                      title: 'The record is right',
                      text: 'The panel sets up HTTPS now. It usually takes a minute.',
                  };
    }
}
