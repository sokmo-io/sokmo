import { useState } from 'react';

/** Which answers of the form stand open to be changed. */
export function useOpened(errors: Record<string, string | undefined>) {
    const [changing, setChanging] = useState<{ app?: boolean; program?: boolean }>({});
    const [detailsOpen, setDetailsOpen] = useState(false);
    const [advancedOpen, setAdvancedOpen] = useState(false);
    /** Asks for a server that the page before this one had named. */
    const [otherServer, setOtherServer] = useState(false);
    return {
        changing,
        toggle: (what: 'app' | 'program') => setChanging((now) => ({ ...now, [what]: !now[what] })),
        changeProgram: () => {
            setDetailsOpen(true);
            setChanging((now) => ({ ...now, program: true }));
        },
        details: detailsOpen || !!errors.runtime || !!errors.binary_name,
        setDetails: setDetailsOpen,
        advanced: advancedOpen,
        setAdvanced: setAdvancedOpen,
        otherServer,
        chooseServer: () => setOtherServer(true),
        /** Opens what holds a wrong answer, and leaves it open while a person corrects it. */
        showErrors: (problems: Record<string, string | undefined>) => {
            if (problems.port || problems.health_path) setAdvancedOpen(true);
            if (problems.runtime || problems.binary_name) setDetailsOpen(true);
            setChanging((now) => ({
                app: now.app || !!problems.runtime,
                program: now.program || !!problems.binary_name,
            }));
        },
        closeAnswers: () => setChanging({}),
        startAgain: () => {
            setChanging({});
            setDetailsOpen(false);
        },
    };
}
