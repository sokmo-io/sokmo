import { router } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { GitHub, Globe, Package, Page, Rollback, Server, Shield } from '@/components/icons';
import { SiteMark } from '@/components/SiteMark';
import type { BranchBuild } from '@/components/SiteRuns';
import { TRUST } from '@/lib/build';
import { cn } from '@/lib/cn';
import type { BuildsOn, SiteBuild, SiteDetail } from '@/types/models';

import { Stop } from './BuildWay';

/** Only what GitHub said. It can also give no answer. */
function aboutTheFile(file?: BranchBuild): string {
    if (file?.builds_branch) return 'Your repository has the build file already.';
    if (file?.workflow === false)
        return 'Your repository needs one file. Sokmo wrote it, and you add it in the next step.';
    if (file?.workflow && file.builds_branch === false)
        return 'Your build file does not build this branch yet. The next step shows the line to add.';
    return 'GitHub Actions needs a build file in your repository.';
}

/** Shows what changes before the next build runs somewhere else. */
export function BuildSwitch({
    site,
    build,
    to,
    file,
    open,
    onClose,
}: {
    site: SiteDetail;
    build: SiteBuild;
    to: BuildsOn;
    /** What GitHub said about the build file. */
    file?: BranchBuild;
    open: boolean;
    onClose: () => void;
}) {
    const [saving, setSaving] = useState(false);
    const [errors, setErrors] = useState<Record<string, string>>({});
    const server = site.server_name ?? 'the server';
    const github = to === 'github';

    function close() {
        setErrors({});
        onClose();
    }
    function save() {
        router.put(
            `/sites/${site.id}/build`,
            { builds_on: to },
            {
                preserveScroll: true,
                onStart: () => {
                    setSaving(true);
                    setErrors({});
                },
                onSuccess: close,
                onError: setErrors,
                onFinish: () => setSaving(false),
            },
        );
    }

    return (
        <Dialog
            open={open}
            onClose={close}
            locked={saving}
            title={github ? 'Build on GitHub Actions?' : `Build on ${server}?`}
            size="lg"
        >
            <div className="flex flex-col gap-4 text-[12.5px]">
                <div className="grid grid-cols-2 gap-2 sm:gap-2.5">
                    <Way title="Now" site={site} place={build.builds_on} />
                    <Way title="After" site={site} place={to} after />
                </div>
                <ul className="grid gap-2.5">
                    {github ? (
                        <Fact mark={<Page size={16} />}>{aboutTheFile(file)}</Fact>
                    ) : (
                        build.composer?.installs_first && (
                            <Fact mark={<Package size={16} />}>
                                Composer is new on {server}. Sokmo installs it with the first build.
                            </Fact>
                        )
                    )}
                    {!github && <Fact mark={<Shield size={16} />}>{TRUST}</Fact>}
                    <Fact mark={<Globe size={16} />}>
                        {build.waiting_push
                            ? `${github ? 'GitHub Actions' : 'The server'} builds the waiting push now.`
                            : 'The site stays as it is. The next push builds the new way.'}
                    </Fact>
                    <Fact mark={<Rollback size={16} />}>
                        {github
                            ? 'Your commands and memory stay saved, so you can come back.'
                            : 'The build file in your repository stays, so you can come back.'}
                    </Fact>
                </ul>
                <FormAlert messages={Object.values(errors)} />
                <ActionBar cancel={close} busy={saving}>
                    <Button data-autofocus onClick={save} loading={saving} loadingText="Saving">
                        {github ? 'Use GitHub Actions' : 'Build on this server'}
                    </Button>
                </ActionBar>
            </div>
        </Dialog>
    );
}

function Way({
    title,
    site,
    place,
    after = false,
}: {
    title: string;
    site: SiteDetail;
    place: SiteBuild['builds_on'];
    after?: boolean;
}) {
    if (place === 'unknown') return <p>{title} · Unknown</p>;
    const github = place === 'github';
    return (
        <div
            className={cn(
                'min-w-0 rounded-lg border p-3 max-[359px]:px-2',
                after ? 'border-line-strong bg-raised' : 'border-line bg-inset',
            )}
        >
            <h3 className="mb-2.5 text-[12px] leading-4 font-medium text-fg-muted">{title}</h3>
            <ol>
                <Stop
                    tight
                    mark={<GitHub size={16} />}
                    name="GitHub"
                    about={github ? 'builds' : 'has the code'}
                    builds={github}
                />
                <Stop
                    tight
                    mark={<Server size={16} />}
                    name={site.server_name ?? 'The server'}
                    about={github ? 'gets the result' : 'builds'}
                    builds={!github}
                />
                <Stop tight mark={<SiteMark site={site} size={18} />} name={site.name} about="live" />
            </ol>
        </div>
    );
}

function Fact({ mark, children }: { mark: ReactNode; children: ReactNode }) {
    return (
        <li className="grid grid-cols-[16px_minmax(0,1fr)] gap-2.5 text-[13px] leading-5 text-pretty text-fg-2">
            <span aria-hidden="true" className="mt-0.5 text-fg-muted">
                {mark}
            </span>
            <span className="[overflow-wrap:anywhere]">{children}</span>
        </li>
    );
}
