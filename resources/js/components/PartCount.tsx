import { cn } from '@/lib/cn';
import { formatNumber } from '@/lib/format';
import type { PartCount as Count } from '@/lib/serverParts';

export function PartCount({ count }: { count: Count }) {
    return (
        <span
            className={cn(
                'num inline-flex h-[18px] min-w-[18px] shrink-0 items-center justify-center rounded-full px-1.5 text-[11px] font-medium',
                count.tone === 'bad' ? 'bg-danger-muted text-danger-fg' : 'bg-attention-muted text-attention-fg',
            )}
        >
            {formatNumber(count.value)}
            <span className="sr-only"> {count.words}</span>
        </span>
    );
}
