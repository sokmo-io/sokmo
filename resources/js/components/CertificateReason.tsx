import { Time } from '@/components/Time';
import { useNow } from '@/hooks/useNow';
import { cn } from '@/lib/cn';
import type { CertificateReason } from '@/types/models';

/** What happened and what to do, with the words of the authority in quotes. */
export const certificateText = ({ text, said }: CertificateReason) => (said ? `${text} “${said}”` : text);

/** When the server asked last, and when it asks again by itself. */
export function CertificateTimes({ reason, className }: { reason: CertificateReason; className?: string }) {
    const now = useNow(30_000);
    const ahead = (at: string | null) => (at && Date.parse(at) > now ? at : null);
    const until = ahead(reason.until);
    const next = ahead(reason.next);
    if (!reason.tried && !until && !next) return null;
    return (
        <p className={cn('flex flex-wrap gap-x-3', className)}>
            {reason.tried && <Time at={reason.tried} prefix="Last try " />}
            {until ? (
                <Time at={until} mode="near" prefix="Possible again " />
            ) : (
                next && <Time at={next} prefix={reason.waits ? 'Asks at the latest ' : 'Next try '} />
            )}
        </p>
    );
}
