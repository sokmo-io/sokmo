import { PartMark } from '@/components/icons/Chips';
import type { PackagesOrigin } from '@/types/models';

const kinds: Record<PackagesOrigin['kind'], { name: string; part: string }> = {
    php: { name: 'PHP packages', part: 'php' },
    frontend: { name: 'JavaScript packages', part: 'node' },
};

/** Whether a build used the packages of the one before, or why not. It stands at the end of a card. */
export function PackagesUsed({ packages = [] }: { packages?: PackagesOrigin[] }) {
    if (packages.length === 0) return null;
    return (
        <dl className="grid gap-2.5 border-t border-line-muted px-4 py-3 text-[12.5px] leading-[18px]">
            {packages.map(({ kind, text }) => (
                <div key={kind} className="flex flex-wrap gap-x-4">
                    <dt className="flex w-[170px] items-center gap-2 font-medium text-fg">
                        <span aria-hidden="true" className="grid size-4 place-items-center">
                            <PartMark part={kinds[kind].part} size={16} />
                        </span>
                        {kinds[kind].name}
                    </dt>
                    <dd className="min-w-0 flex-[1_1_220px] text-pretty text-fg-muted">{text}</dd>
                </div>
            ))}
        </dl>
    );
}
