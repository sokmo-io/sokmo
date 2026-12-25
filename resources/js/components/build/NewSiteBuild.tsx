import { useId, type ReactNode } from 'react';

import { Card, CardHeader } from '@/components/Card';
import { ValidationMessage } from '@/components/Field';
import { GitHub, Globe, Package, Server } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import type { BuildComposer, BuildsOn } from '@/types/models';

import { BuildPlaces } from './BuildPlaces';

/** Where a new Laravel PHP site is built, and what happens there after each push. */
export function NewSiteBuild({
    value,
    onChange,
    suggested,
    refusal,
    hasFile,
    buildsBranch,
    branch,
    server = 'the server',
    composer,
    error,
    className,
}: {
    value: BuildsOn;
    onChange: (place: BuildsOn) => void;
    suggested: BuildsOn;
    /** Why the server cannot build it. */
    refusal: string | null;
    hasFile: boolean;
    /** Whether a push to the branch starts that file. Nothing when Sokmo cannot tell. */
    buildsBranch?: boolean | null;
    branch: string;
    server?: string;
    composer?: BuildComposer | null;
    error?: string;
    className?: string;
}) {
    const id = useId();
    return (
        <Card as="section" aria-labelledby={`${id}-title`} className={className}>
            <CardHeader id={`${id}-title`} title="Where it is built" icon="rocket" />
            <div className="grid gap-3 px-4 pt-0.5 pb-4">
                <BuildPlaces
                    value={value}
                    onChange={onChange}
                    suggested={suggested}
                    refused={refusal !== null}
                    hasFile={hasFile}
                    labelledBy={`${id}-title`}
                    describedBy={error ? `${id}-error` : refusal ? `${id}-refusal` : undefined}
                    invalid={Boolean(error)}
                />
                {error && <ValidationMessage id={`${id}-error`}>{error}</ValidationMessage>}
                {value === 'server' && <AfterEachPush />}
            </div>
            {refusal && (
                <p
                    id={`${id}-refusal`}
                    className="flex items-start gap-2.5 border-t border-line px-4 py-3 text-[12.5px] leading-[18px] text-fg-muted"
                >
                    <Server size={16} aria-hidden="true" className="mt-px shrink-0" />
                    <span className="min-w-0 text-pretty [overflow-wrap:anywhere]">{refusal}</span>
                </p>
            )}
            {value === 'server' && composer?.installs_first && (
                <Fact icon={<PartMark part="composer" size={24} />} title="Composer">
                    New on {server}. Sokmo installs it with this site.
                </Fact>
            )}
            {value === 'github' && !refusal && (
                <Fact icon={<GitHub size={18} />} title={`GitHub builds, ${server} only gets the result`}>
                    {!hasFile
                        ? 'Sokmo wrote the build file for this app. Add it to your repository once.'
                        : buildsBranch
                          ? `Each push to ${branch} builds there, and Sokmo puts the result live.`
                          : buildsBranch === false
                            ? `Your build file does not build ${branch} yet. Add the branch to it.`
                            : `Check that your build file builds ${branch}. Sokmo could not tell.`}
                </Fact>
            )}
        </Card>
    );
}

function Fact({ icon, title, children }: { icon: ReactNode; title: string; children: ReactNode }) {
    return (
        <div className="flex items-center gap-3 border-t border-line px-4 py-3">
            <span
                aria-hidden="true"
                className="grid size-[34px] shrink-0 place-items-center rounded-lg border border-line-strong bg-raised text-fg-2"
            >
                {icon}
            </span>
            <span className="min-w-0">
                <span className="block text-[13px] leading-5 font-medium [overflow-wrap:anywhere] text-fg">
                    {title}
                </span>
                <span className="block text-[12px] leading-4 text-pretty [overflow-wrap:anywhere] text-fg-muted">
                    {children}
                </span>
            </span>
        </div>
    );
}

const stations = [
    { name: 'Code', mark: GitHub },
    { name: 'Packages', mark: Package },
    { name: 'Live', mark: Globe },
];

function AfterEachPush() {
    return (
        <div className="rounded-[10px] border border-line bg-inset px-3.5 pt-3 pb-3.5 motion-safe:animate-fade-in">
            <p className="text-[12.5px] leading-[18px] text-fg-muted">After each push</p>
            <ol className="mt-3 grid grid-cols-3">
                {stations.map(({ name, mark: Mark }) => (
                    <li
                        key={name}
                        className="relative flex flex-col items-center text-center not-last:after:absolute not-last:after:top-4 not-last:after:left-[calc(50%+23px)] not-last:after:h-0.5 not-last:after:w-[calc(100%-46px)] not-last:after:rounded-full not-last:after:bg-line-strong"
                    >
                        <span
                            aria-hidden="true"
                            className="grid size-[34px] place-items-center rounded-[10px] border border-line-strong bg-raised text-fg-2"
                        >
                            <Mark size={16} />
                        </span>
                        <span className="mt-[7px] text-[12.5px] leading-5 font-medium text-fg">{name}</span>
                    </li>
                ))}
            </ol>
        </div>
    );
}
