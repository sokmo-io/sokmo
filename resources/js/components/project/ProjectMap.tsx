import type { ProjectPicture } from '@/lib/projectMap';
import type { ProjectServer, ProjectSite } from '@/types/pages';

import { FleetGroup, FleetRest } from './Fleet';
import { Pair, Several, Solo } from './ServerCards';

/**
 * The servers of a project: app servers on the left, their database server on the right and the line between
 * them. Without `sites` the servers only say how many they have. The page around it is the container `page`.
 */
export function ProjectMap({
    project,
    picture: { groups, alone },
    servers,
    sites,
}: {
    project: string;
    picture: ProjectPicture;
    servers: ProjectServer[];
    sites: ProjectSite[] | null;
}) {
    if (!sites) {
        return (
            <div className="grid min-w-0 gap-3.5">
                {groups.map((group) => (
                    <FleetGroup key={group.keeper.id} group={group} />
                ))}
                {alone.length > 0 && <FleetRest servers={alone} others={groups.length > 0} />}
            </div>
        );
    }
    return (
        <div className="grid min-w-0 gap-3.5">
            {groups.map((group) =>
                group.apps.length === 1 ? (
                    <Pair key={group.keeper.id} group={group} project={project} sites={sites} />
                ) : (
                    <Several key={group.keeper.id} group={group} project={project} sites={sites} />
                ),
            )}
            {alone.map((server) => (
                <Solo key={server.id} server={server} project={project} sites={sites} servers={servers} />
            ))}
        </div>
    );
}
