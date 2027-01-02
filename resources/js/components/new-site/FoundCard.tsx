import { useEffect, useRef } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Field } from '@/components/Field';
import { Picker } from '@/components/Picker';
import { FindingsLoading, FolderAppList, LookedFor } from '@/components/RepositoryFindings';
import { GitHubError } from '@/components/SiteSource';
import { lookedFor, notLaravel } from '@/lib/findings';
import { BinaryField, PhpVersion, RuntimeField } from './AppFields';
import { CannotDeploy } from './CannotDeploy';
import { FoundApp } from './FoundApp';
import { TryAgain } from './TryAgain';
import type { NewSite } from './useNewSite';

function RepositoryName({ site }: { site: NewSite }) {
    const { form, errors } = site;
    return (
        <div className="grid min-w-0 content-start gap-1.5 max-sm:gap-2.5">
            <div className="flex min-h-4 items-center justify-between gap-3">
                <span className="text-[12.5px] font-medium text-fg">Repository</span>
                <Button
                    variant="default"
                    size="sm"
                    className="-my-2"
                    aria-label="Change the repository"
                    aria-describedby={errors.repository ? 'repository-error' : undefined}
                    onClick={() => site.set('repository', '')}
                >
                    Change
                </Button>
            </div>
            <span className="flex min-w-0 items-center font-mono text-[13px] [overflow-wrap:anywhere] text-fg sm:min-h-8">
                {form.data.repository}
            </span>
            {errors.repository && (
                <p id="repository-error" role="alert" className="text-xs text-danger-fg">
                    {errors.repository}
                </p>
            )}
        </div>
    );
}

function BranchField({ site }: { site: NewSite }) {
    const { branch } = site.form.data;
    const { branches, hasBranch } = site.reading;
    return (
        <div className="grid min-w-0 content-start gap-2">
            <Field label="Branch" error={site.errors.branch}>
                {({ id, invalid, describedBy }) => (
                    <Picker
                        label="Branch"
                        id={id}
                        describedBy={describedBy}
                        invalid={invalid}
                        disabled={!branches.data?.branches.length}
                        value={hasBranch ? branch : ''}
                        placeholder={
                            branches.loading
                                ? 'Loading branches…'
                                : branches.data?.branches.length
                                  ? 'Choose a branch'
                                  : branches.error
                                    ? 'Could not load branches'
                                    : 'No branches'
                        }
                        searchPlaceholder="Find a branch"
                        searchable={(branches.data?.branches.length ?? 0) > 1}
                        options={(branches.data?.branches ?? []).map((name) => ({
                            value: name,
                            label: name,
                        }))}
                        onChange={(name) => site.set('branch', name)}
                    />
                )}
            </Field>
            {branches.error && <GitHubError status={branches.error} retry={branches.retry} />}
            {branches.data?.branches.length === 0 && (
                <p className="text-xs text-fg-muted">
                    Push your first commit.{' '}
                    <Button variant="default" size="sm" onClick={branches.retry}>
                        Check again
                    </Button>
                </p>
            )}
        </div>
    );
}

/** The same answers by hand, when the files do not say what the app is. */
function ByHand({ site }: { site: NewSite }) {
    const { source, project } = site.reading;
    return (
        <div className="grid gap-4 border-t border-line px-4 pt-4 pb-5">
            {source.loading ? (
                <p className="text-xs text-fg-muted">Sokmo still reads the repository.</p>
            ) : (
                <div role="status" className="grid gap-2.5">
                    <div className="flex min-h-7 items-center justify-between gap-3">
                        <p className="text-[13px] font-medium text-fg">
                            {project ? notLaravel(project) : 'Couldn’t read the repository'}
                        </p>
                        {lookedFor(project).some((one) => one.state === 'unread') && (
                            <TryAgain onClick={source.retry} />
                        )}
                    </div>
                    <LookedFor project={project} />
                </div>
            )}
            <RuntimeField site={site} />
            {site.php ? <PhpVersion site={site} /> : <BinaryField site={site} />}
        </div>
    );
}

/** The repository, its branch, and what Sokmo found there. */
export function FoundCard({ site }: { site: NewSite }) {
    const { found, stopped } = site;
    const { repository, branch } = site.form.data;
    const { apps, laravelApps, folder, source, project, waiting, byHand, fillInByHand } = site.reading;
    const title = useRef<HTMLHeadingElement>(null);
    useEffect(() => {
        if (!repository) return;
        // The list of repositories may have been scrolled far down.
        window.scrollTo(0, 0);
        title.current?.focus({ preventScroll: true });
    }, [repository]);
    return (
        <Card as="section" aria-labelledby="found-title">
            <CardHeader
                title={
                    <span ref={title} id="found-title" tabIndex={-1} className="outline-none">
                        What we found
                    </span>
                }
                icon="search"
            />
            <div className="grid gap-4 border-t border-line px-4 pt-3 pb-4 sm:grid-cols-2">
                <RepositoryName site={site} />
                <BranchField site={site} />
            </div>
            <div aria-busy={source.loading || undefined}>
                {laravelApps.length > 0 && !byHand && (
                    <FolderAppList apps={apps!.list} more={apps!.more} value={folder} onChange={site.chooseFolder} />
                )}
                {stopped && <CannotDeploy site={site} />}
                {waiting && <FindingsLoading key={branch} byHand={fillInByHand} />}
                {!stopped && found.length > 0 && project?.kind.value && site.runtime && (
                    <FoundApp site={site} project={project} kind={project.kind.value} runtime={site.runtime} />
                )}
                {!waiting && !found.length && !stopped && <ByHand site={site} />}
            </div>
        </Card>
    );
}
