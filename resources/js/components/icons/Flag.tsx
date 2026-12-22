import au from 'flag-icons/flags/4x3/au.svg';
import be from 'flag-icons/flags/4x3/be.svg';
import br from 'flag-icons/flags/4x3/br.svg';
import ca from 'flag-icons/flags/4x3/ca.svg';
import ch from 'flag-icons/flags/4x3/ch.svg';
import cl from 'flag-icons/flags/4x3/cl.svg';
import de from 'flag-icons/flags/4x3/de.svg';
import dk from 'flag-icons/flags/4x3/dk.svg';
import es from 'flag-icons/flags/4x3/es.svg';
import fi from 'flag-icons/flags/4x3/fi.svg';
import fr from 'flag-icons/flags/4x3/fr.svg';
import gb from 'flag-icons/flags/4x3/gb.svg';
import hk from 'flag-icons/flags/4x3/hk.svg';
import id from 'flag-icons/flags/4x3/id.svg';
import ie from 'flag-icons/flags/4x3/ie.svg';
import il from 'flag-icons/flags/4x3/il.svg';
import india from 'flag-icons/flags/4x3/in.svg';
import it from 'flag-icons/flags/4x3/it.svg';
import jp from 'flag-icons/flags/4x3/jp.svg';
import kr from 'flag-icons/flags/4x3/kr.svg';
import mx from 'flag-icons/flags/4x3/mx.svg';
import my from 'flag-icons/flags/4x3/my.svg';
import nl from 'flag-icons/flags/4x3/nl.svg';
import no from 'flag-icons/flags/4x3/no.svg';
import pl from 'flag-icons/flags/4x3/pl.svg';
import se from 'flag-icons/flags/4x3/se.svg';
import sg from 'flag-icons/flags/4x3/sg.svg';
import th from 'flag-icons/flags/4x3/th.svg';
import us from 'flag-icons/flags/4x3/us.svg';
import za from 'flag-icons/flags/4x3/za.svg';

import { cn } from '@/lib/cn';
import type { Country, Place } from '@/lib/places';

const flags: Record<Country, string> = {
    au,
    be,
    br,
    ca,
    ch,
    cl,
    de,
    dk,
    es,
    fi,
    fr,
    gb,
    hk,
    id,
    ie,
    il,
    in: india,
    it,
    jp,
    kr,
    mx,
    my,
    nl,
    no,
    pl,
    se,
    sg,
    th,
    us,
    za,
};

/** A country's flag. The place stands beside it in words, so it says nothing by itself. */
export function Flag({ country, className }: { country: Country; className?: string }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'relative block h-3 w-4 shrink-0 overflow-hidden rounded-[2px] after:absolute after:inset-0 after:rounded-[2px] after:border after:border-black/15 after:content-[""] dark:after:border-white/20',
                className,
            )}
        >
            <img src={flags[country]} alt="" width={16} height={12} className="block size-full" />
        </span>
    );
}

/** Where a server stands. The flag says the country; who points at it, or listens, gets it in words. */
export function PlaceName({ place, className }: { place: Place; className?: string }) {
    return (
        <span title={place.name} className={cn('inline-flex items-center gap-1.5 align-top', className)}>
            {place.country && <Flag country={place.country} />}
            <span aria-hidden="true">{place.city}</span>
            <span className="sr-only">{place.name}</span>
        </span>
    );
}
