import { Button } from '@/components/Button';
import { OtherAppList, Stopped } from '@/components/RepositoryFindings';
import { whyNot } from '@/lib/findings';
import { TryAgain } from './TryAgain';
import type { NewSite } from './useNewSite';

/** Nothing here can become a site: why, and what to do instead. */
export function CannotDeploy({ site }: { site: NewSite }) {
    const { folder, laravelApps, apps, project, retryApps, fillInByHand } = site.reading;
    if (folder) {
        return (
            <Stopped
                title="Sokmo cannot deploy from a folder yet"
                actions={
                    <>
                        <Button variant="default" onClick={() => site.set('repository', '')}>
                            Choose another repository
                        </Button>
                        <Button variant="invisible" onClick={fillInByHand}>
                            Use my own workflow
                        </Button>
                    </>
                }
            >
                <p>
                    Its build workflow packs the top of the repository, not <code className="text-fg">{folder}</code>.
                    Give this app a repository of its own, or write a workflow that packs only this folder.
                </p>
            </Stopped>
        );
    }
    if (laravelApps.length) return null;
    const why = project && whyNot(project, apps);
    return (
        <>
            {why && (
                <Stopped
                    app={why.app}
                    title={why.title}
                    actions={
                        <>
                            <Button variant="primary" onClick={() => site.set('repository', '')}>
                                Choose another repository
                            </Button>
                            {apps?.unread && <TryAgain onClick={retryApps} />}
                            <Button variant="invisible" onClick={fillInByHand}>
                                Fill it in yourself
                            </Button>
                        </>
                    }
                >
                    <p>{why.text}</p>
                </Stopped>
            )}
            {!project?.other && (apps?.list.length ?? 0) > 1 && <OtherAppList apps={apps!.list} />}
        </>
    );
}
