import { Fragment, type ReactNode } from 'react';

import { Folder, Globe } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { SiteMark } from '@/components/SiteMark';
import { cn } from '@/lib/cn';
import { listPlaces, type Kept, type Keeper, type RedisSite } from '@/lib/redis';

/** The mark of a place, in the size of a row. */
export function KeeperMark({ keeper, size = 20 }: { keeper: Keeper; size?: number }) {
    if (keeper.part) return <PartMark part={keeper.part} size={size} />;
    const Mark = keeper.name === 'Cookies' ? Globe : Folder;
    return <Mark size={size === 20 ? 18 : 16} className="text-fg-2" />;
}

/** The app, and a way to each place where it keeps something. */
export function Ways({ title, site, kept, fresh }: { title: string; site: RedisSite; kept: Kept[]; fresh?: string }) {
    const at = (index: number) => `${(100 * (index + 0.5)) / kept.length}%`;
    return (
        <div className="min-w-0">
            <h3 className="pb-1 text-[12px] leading-4 text-fg-muted">{title}</h3>
            <div className="grid grid-cols-[minmax(0,104px)_28px_minmax(0,1fr)] sm:grid-cols-[minmax(0,140px)_36px_minmax(0,1fr)]">
                <div className="flex min-w-0 items-center">
                    <Box mark={<SiteMark site={site} size={20} />} name={site.name} />
                </div>
                <div aria-hidden="true" className="relative">
                    <i className="absolute top-1/2 left-0 w-1/2 border-t border-line-strong" />
                    {kept.length > 1 && (
                        <i
                            className="absolute left-1/2 border-l border-line-strong"
                            style={{ top: at(0), bottom: at(0) }}
                        />
                    )}
                    {kept.map(({ keeper }, index) => (
                        <i
                            key={keeper.name}
                            className={cn(
                                'absolute right-0 left-1/2 border-t',
                                keeper.name === fresh ? 'border-accent-fg' : 'border-line-strong',
                            )}
                            style={{ top: at(index) }}
                        />
                    ))}
                </div>
                <ul className="grid min-w-0 auto-rows-fr">
                    {kept.map(({ keeper, places }) => (
                        <li key={keeper.name} className="flex min-w-0 py-1">
                            <Box
                                mark={<KeeperMark keeper={keeper} />}
                                name={keeper.name}
                                note={listPlaces(places)}
                                fresh={keeper.name === fresh}
                            />
                        </li>
                    ))}
                </ul>
            </div>
        </div>
    );
}

function Box({ mark, name, note, fresh }: { mark: ReactNode; name: string; note?: string; fresh?: boolean }) {
    return (
        <div
            className={cn(
                'flex min-h-[52px] w-full min-w-0 items-center gap-2.5 rounded-lg border px-2.5 py-1.5 sm:px-3',
                fresh ? 'border-accent-line bg-accent-muted' : 'border-line-strong bg-subtle',
            )}
        >
            <span aria-hidden="true" className="grid w-5 shrink-0 place-items-center">
                {mark}
            </span>
            <span className="min-w-0 flex-1">
                <span title={name} className="block truncate text-[13px] leading-5 font-medium text-fg">
                    {name}
                </span>
                {note && (
                    <span className="block text-[12px] leading-4 text-fg-2">
                        {/* "sign-ins" stays one word on a phone. */}
                        {note.split(' ').map((word, index) => (
                            <Fragment key={word}>
                                {index > 0 && ' '}
                                <span className="whitespace-nowrap">{word}</span>
                            </Fragment>
                        ))}
                    </span>
                )}
            </span>
        </div>
    );
}
