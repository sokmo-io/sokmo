import { Button } from '@/components/Button';
import { Key } from '@/components/icons';
import { AppPicture, BranchChanges, CardFoot, FindingCell, Need, wide } from '@/components/RepositoryFindings';
import {
    atAGlance,
    cannotRun,
    deployCheck,
    keysToAdd,
    listed,
    phpNeeds,
    type AppKind,
    type Finding,
    type Project,
} from '@/lib/findings';
import { plural } from '@/lib/format';
import { kindName } from '@/lib/kinds';
import type { Runtime } from '@/types/models';
import { BinaryField, PhpVersion, RuntimeField } from './AppFields';
import { TryAgain } from './TryAgain';
import type { NewSite } from './useNewSite';

/** A wrong name fails the first deploy, except where Sokmo's own workflow gives a Go program its name. */
function isProgramUnsure({ runtime, binaryTouched, opened, reading: { source } }: NewSite) {
    return (
        runtime !== 'php' &&
        !binaryTouched &&
        !opened.changing.program &&
        (!source.data?.binary || source.data.program?.certainty === 'guessed') &&
        !(runtime === 'go' && source.data?.workflow === false)
    );
}

/** What a person should know or do before this app can run. */
function Needs({ site, project }: { site: NewSite; project: Project }) {
    const { php, php_version, phpRefused, onServer, binary_name } = site;
    const { source, folder, laravelApps } = site.reading;
    const check = deployCheck(
        site.health_path,
        site.form.data.health_path === null && !site.ownRuntime ? project : undefined,
    );
    return (
        <ul>
            {check && (
                <Need
                    action={
                        <Button
                            size="sm"
                            variant="default"
                            aria-label="Change the page Sokmo checks"
                            onClick={site.opened.changeHealthPath}
                        >
                            Change
                        </Button>
                    }
                >
                    {check}
                </Need>
            )}
            {phpRefused && (
                <Need
                    action={
                        <Button size="sm" variant="default" onClick={() => site.set('php_version', null)}>
                            Use {php?.suggested}
                        </Button>
                    }
                >
                    You chose PHP {php_version}, and your app does not accept it on this branch.
                </Need>
            )}
            {folder && !onServer && (
                <Need>
                    Sokmo deploys what {source.data?.workflow_file?.split('/').at(-1) ?? 'your workflow'} packs. It has
                    to pack only <code>{folder}</code>.
                    {laravelApps.length > 1 &&
                        ' Each site of this branch gets the same build, so only one of these apps can be live.'}
                </Need>
            )}
            {isProgramUnsure(site) && (
                <Need
                    action={
                        <Button
                            size="sm"
                            variant="default"
                            aria-label="Change the program"
                            onClick={site.opened.changeProgram}
                        >
                            Change
                        </Button>
                    }
                >
                    The program is probably called <span className="font-medium text-fg">{binary_name}</span>. Your
                    build has to make a file with that name.
                </Need>
            )}
            {cannotRun(project) && <Need>{cannotRun(project)}</Need>}
            {php &&
                phpNeeds(php, php_version, onServer ? undefined : source.data).map((need) => (
                    <Need key={need}>{need}</Need>
                ))}
            {project.unread.length > 0 && (
                <Need action={<TryAgain onClick={source.retry} />}>
                    {listed(project.unread)} could not be read, so something may be missing here.
                </Need>
            )}
            {source.data?.workflow === null && !onServer && (
                <Need action={<TryAgain onClick={source.retry} />}>Couldn’t check the build workflow.</Need>
            )}
        </ul>
    );
}

function AppCell({
    site,
    runtime,
    finding,
    whole,
}: {
    site: NewSite;
    runtime: Runtime;
    finding: Finding;
    whole: boolean;
}) {
    const { ownRuntime, errors } = site;
    const { changing, toggle } = site.opened;
    return (
        <FindingCell
            whole={whole}
            finding={ownRuntime ? { ...finding, value: kindName[runtime] } : finding}
            runtime={runtime}
            chosen={ownRuntime}
            field={(changing.app || errors.runtime) && <RuntimeField site={site} />}
            action={
                <Button
                    size="sm"
                    variant="invisible"
                    aria-label={changing.app ? undefined : 'Change the app'}
                    onClick={() => toggle('app')}
                >
                    {changing.app ? 'Done' : 'Change'}
                </Button>
            }
        />
    );
}

function ProgramCell({ site, finding, whole }: { site: NewSite; finding: Finding; whole: boolean }) {
    const { binary_name, binaryTouched, errors } = site;
    const { changing, toggle } = site.opened;
    const { source } = site.reading;
    const own = binaryTouched && binary_name !== source.data?.binary;
    const open = changing.program || !!errors.binary_name;
    return (
        <FindingCell
            whole={whole}
            finding={{
                ...finding,
                value: binary_name,
                // Without a name in its files it is the repository's.
                certainty: source.data?.binary ? finding.certainty : 'guessed',
            }}
            chosen={own}
            field={open && <BinaryField site={site} focus={changing.program} />}
            action={
                <Button
                    size="sm"
                    variant="invisible"
                    aria-label={open ? undefined : 'Change the program'}
                    onClick={() => toggle('program')}
                >
                    {open ? 'Done' : 'Change'}
                </Button>
            }
        />
    );
}

/** The app of the branch: its picture, what it needs, and every finding for who wants to see it. */
export function FoundApp({
    site,
    project,
    kind,
    runtime,
}: {
    site: NewSite;
    project: Project;
    kind: AppKind;
    runtime: Runtime;
}) {
    const { found, ownRuntime, opened } = site;
    const { details } = opened;
    const keys = keysToAdd(project);
    return (
        <>
            <AppPicture
                key={site.form.data.branch}
                runtime={runtime}
                kind={kind}
                {...atAGlance(project)}
                {...(ownRuntime && { name: kindName[runtime] })}
            />
            <BranchChanges changes={site.changes} />
            {site.php && (
                <div className="border-t border-line px-4 py-3">
                    <PhpVersion site={site} />
                </div>
            )}
            <Needs site={site} project={project} />
            <CardFoot
                action={
                    <Button
                        size="sm"
                        variant="invisible"
                        className="-mr-2 max-sm:my-1.5"
                        aria-expanded={details}
                        aria-controls={details ? 'found-details' : undefined}
                        onClick={() => opened.setDetails(!details)}
                    >
                        {details ? 'Hide details' : 'See details'}
                    </Button>
                }
            >
                {keys > 0 && (
                    <>
                        <Key size={14} aria-hidden="true" />
                        {plural(keys, 'key')} to add after you create the site
                    </>
                )}
            </CardFoot>
            {details && (
                <ul id="found-details" className="grid motion-safe:animate-fade-in sm:grid-cols-2">
                    {found.map((finding, index) => {
                        const whole = wide(found, index);
                        if (finding.id === 'app') {
                            return <AppCell key="app" site={site} runtime={runtime} finding={finding} whole={whole} />;
                        }
                        if (finding.id === 'program') {
                            return <ProgramCell key="program" site={site} finding={finding} whole={whole} />;
                        }
                        return <FindingCell key={finding.id} finding={finding} whole={whole} />;
                    })}
                </ul>
            )}
        </>
    );
}
