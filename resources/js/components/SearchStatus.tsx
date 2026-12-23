import { cn } from '@/lib/cn';
import { loadSearchIndex, useSearchIndex } from '@/lib/searchIndex';

import { Button } from './Button';
import { Skeleton } from './Skeleton';

/** What a list from the search index shows while the sites are on their way, or when they did not come. */
export function SearchStatus({ rows, places }: { rows: number; /** As high as rows with a mark. */ places?: boolean }) {
    const { index, problem } = useSearchIndex();
    if (index) {
        return null;
    }
    if (problem) {
        const moved = problem === 'moved';
        return (
            <div role="alert" className="flex items-center justify-between gap-3 px-2.5 py-1.5 text-[12px] text-fg-2">
                {moved ? 'You switched to another team in another tab.' : 'Couldn’t load your sites.'}
                <Button size="sm" onClick={() => (moved ? window.location.assign('/') : void loadSearchIndex())}>
                    {moved ? 'Open that team' : 'Try again'}
                </Button>
            </div>
        );
    }
    return (
        <div role="status">
            <span className="sr-only">Loading sites…</span>
            {Array.from({ length: rows }, (_, row) => (
                <div
                    key={row}
                    className={cn(
                        'flex items-center px-2.5 text-[12px]',
                        places ? 'min-h-11' : 'min-h-8 pointer-coarse:min-h-11',
                    )}
                >
                    <Skeleton className={['w-32', 'w-40', 'w-24'][row % 3]} />
                </div>
            ))}
        </div>
    );
}
