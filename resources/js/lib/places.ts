/** The countries that have a flag in `components/icons/Flag.tsx`. */
export const countries = {
    au: 'Australia',
    be: 'Belgium',
    br: 'Brazil',
    ca: 'Canada',
    ch: 'Switzerland',
    cl: 'Chile',
    de: 'Germany',
    dk: 'Denmark',
    es: 'Spain',
    fi: 'Finland',
    fr: 'France',
    gb: 'UK',
    hk: 'Hong Kong',
    id: 'Indonesia',
    ie: 'Ireland',
    il: 'Israel',
    in: 'India',
    it: 'Italy',
    jp: 'Japan',
    kr: 'South Korea',
    mx: 'Mexico',
    my: 'Malaysia',
    nl: 'Netherlands',
    no: 'Norway',
    pl: 'Poland',
    se: 'Sweden',
    sg: 'Singapore',
    th: 'Thailand',
    us: 'USA',
    za: 'South Africa',
} as const;

export type Country = keyof typeof countries;

type City = [name: string, country: Country];

/** Most providers build a region's code from the code of a city: `nyc3`, `fi-hel1`, `fsn1-dc14`, `us-ord`. */
const cities: Record<string, City> = {
    ams: ['Amsterdam', 'nl'],
    ash: ['Ashburn', 'us'],
    atl: ['Atlanta', 'us'],
    blr: ['Bangalore', 'in'],
    bom: ['Mumbai', 'in'],
    cdg: ['Paris', 'fr'],
    cgk: ['Jakarta', 'id'],
    chi: ['Chicago', 'us'],
    cph: ['Copenhagen', 'dk'],
    del: ['Delhi', 'in'],
    dfw: ['Dallas', 'us'],
    ewr: ['New Jersey', 'us'],
    fra: ['Frankfurt', 'de'],
    fsn: ['Falkenstein', 'de'],
    gru: ['São Paulo', 'br'],
    hel: ['Helsinki', 'fi'],
    hil: ['Hillsboro', 'us'],
    hnl: ['Honolulu', 'us'],
    iad: ['Washington', 'us'],
    icn: ['Seoul', 'kr'],
    itm: ['Osaka', 'jp'],
    jnb: ['Johannesburg', 'za'],
    lax: ['Los Angeles', 'us'],
    lhr: ['London', 'gb'],
    lon: ['London', 'gb'],
    maa: ['Chennai', 'in'],
    mad: ['Madrid', 'es'],
    man: ['Manchester', 'gb'],
    mel: ['Melbourne', 'au'],
    mex: ['Mexico City', 'mx'],
    mia: ['Miami', 'us'],
    mil: ['Milan', 'it'],
    nbg: ['Nuremberg', 'de'],
    nrt: ['Tokyo', 'jp'],
    nyc: ['New York', 'us'],
    ord: ['Chicago', 'us'],
    osa: ['Osaka', 'jp'],
    par: ['Paris', 'fr'],
    ric: ['Richmond', 'us'],
    sao: ['São Paulo', 'br'],
    scl: ['Santiago', 'cl'],
    sea: ['Seattle', 'us'],
    sfo: ['San Francisco', 'us'],
    sgp: ['Singapore', 'sg'],
    sin: ['Singapore', 'sg'],
    sjc: ['Silicon Valley', 'us'],
    sjo: ['San Jose', 'us'],
    sto: ['Stockholm', 'se'],
    svg: ['Stavanger', 'no'],
    syd: ['Sydney', 'au'],
    tlv: ['Tel Aviv', 'il'],
    tor: ['Toronto', 'ca'],
    tyo: ['Tokyo', 'jp'],
    waw: ['Warsaw', 'pl'],
    yto: ['Toronto', 'ca'],
};

/** These name a direction instead, and the same code can be another place at another provider. */
const regions: Record<string, Record<string, City>> = {
    aws: {
        'us-east-1': ['Virginia', 'us'],
        'us-east-2': ['Ohio', 'us'],
        'us-west-1': ['California', 'us'],
        'us-west-2': ['Oregon', 'us'],
        'ca-central-1': ['Montréal', 'ca'],
        'ca-west-1': ['Calgary', 'ca'],
        'mx-central-1': ['Querétaro', 'mx'],
        'sa-east-1': ['São Paulo', 'br'],
        'eu-west-1': ['Dublin', 'ie'],
        'eu-west-2': ['London', 'gb'],
        'eu-west-3': ['Paris', 'fr'],
        'eu-central-1': ['Frankfurt', 'de'],
        'eu-central-2': ['Zurich', 'ch'],
        'eu-north-1': ['Stockholm', 'se'],
        'eu-south-1': ['Milan', 'it'],
        'eu-south-2': ['Aragón', 'es'],
        'ap-south-1': ['Mumbai', 'in'],
        'ap-south-2': ['Hyderabad', 'in'],
        'ap-east-1': ['Hong Kong', 'hk'],
        'ap-southeast-1': ['Singapore', 'sg'],
        'ap-southeast-2': ['Sydney', 'au'],
        'ap-southeast-3': ['Jakarta', 'id'],
        'ap-southeast-4': ['Melbourne', 'au'],
        'ap-southeast-5': ['Kuala Lumpur', 'my'],
        'ap-southeast-7': ['Bangkok', 'th'],
        'ap-northeast-1': ['Tokyo', 'jp'],
        'ap-northeast-2': ['Seoul', 'kr'],
        'ap-northeast-3': ['Osaka', 'jp'],
        'af-south-1': ['Cape Town', 'za'],
        'il-central-1': ['Tel Aviv', 'il'],
    },
    google: {
        'us-central1': ['Iowa', 'us'],
        'us-east1': ['South Carolina', 'us'],
        'us-east4': ['Virginia', 'us'],
        'us-east5': ['Columbus', 'us'],
        'us-south1': ['Dallas', 'us'],
        'us-west1': ['Oregon', 'us'],
        'us-west2': ['Los Angeles', 'us'],
        'us-west3': ['Salt Lake City', 'us'],
        'us-west4': ['Las Vegas', 'us'],
        'northamerica-northeast1': ['Montréal', 'ca'],
        'northamerica-northeast2': ['Toronto', 'ca'],
        'southamerica-east1': ['São Paulo', 'br'],
        'southamerica-west1': ['Santiago', 'cl'],
        'europe-west1': ['Saint-Ghislain', 'be'],
        'europe-west2': ['London', 'gb'],
        'europe-west3': ['Frankfurt', 'de'],
        'europe-west4': ['Eemshaven', 'nl'],
        'europe-west6': ['Zurich', 'ch'],
        'europe-west8': ['Milan', 'it'],
        'europe-west9': ['Paris', 'fr'],
        'europe-west10': ['Berlin', 'de'],
        'europe-west12': ['Turin', 'it'],
        'europe-southwest1': ['Madrid', 'es'],
        'europe-north1': ['Hamina', 'fi'],
        'europe-central2': ['Warsaw', 'pl'],
        'asia-south1': ['Mumbai', 'in'],
        'asia-south2': ['Delhi', 'in'],
        'asia-southeast1': ['Singapore', 'sg'],
        'asia-southeast2': ['Jakarta', 'id'],
        'asia-east2': ['Hong Kong', 'hk'],
        'asia-northeast1': ['Tokyo', 'jp'],
        'asia-northeast2': ['Osaka', 'jp'],
        'asia-northeast3': ['Seoul', 'kr'],
        'australia-southeast1': ['Sydney', 'au'],
        'australia-southeast2': ['Melbourne', 'au'],
        'africa-south1': ['Johannesburg', 'za'],
        'me-west1': ['Tel Aviv', 'il'],
    },
    akamai: {
        'us-east': ['Newark', 'us'],
        'us-central': ['Dallas', 'us'],
        'us-west': ['Fremont', 'us'],
        'us-southeast': ['Atlanta', 'us'],
        'ca-central': ['Toronto', 'ca'],
        'eu-west': ['London', 'gb'],
        'eu-central': ['Frankfurt', 'de'],
        'ap-west': ['Mumbai', 'in'],
        'ap-south': ['Singapore', 'sg'],
        'ap-northeast': ['Tokyo', 'jp'],
        'ap-southeast': ['Sydney', 'au'],
    },
    alibaba: {
        'us-east-1': ['Virginia', 'us'],
        'us-west-1': ['Silicon Valley', 'us'],
        'eu-central-1': ['Frankfurt', 'de'],
        'eu-west-1': ['London', 'gb'],
        'ap-northeast-1': ['Tokyo', 'jp'],
        'ap-northeast-2': ['Seoul', 'kr'],
        'ap-southeast-1': ['Singapore', 'sg'],
        'ap-southeast-3': ['Kuala Lumpur', 'my'],
        'ap-southeast-5': ['Jakarta', 'id'],
        'ap-southeast-7': ['Bangkok', 'th'],
        'cn-hongkong': ['Hong Kong', 'hk'],
    },
};

export interface Place {
    /** "Falkenstein", or the provider's own code when nobody knows it here. */
    city: string;
    /** "Falkenstein, Germany" */
    name: string;
    country?: Country;
}

/** Somebody can type any region, also `constructor`. */
function own<T>(table: Record<string, T>, key: string): T | undefined {
    return Object.hasOwn(table, key) ? table[key] : undefined;
}

/** Where a provider's region is. */
export function placeOf(provider: string, region: string | null | undefined): Place | null {
    const code = region?.trim().toLowerCase();
    if (!code) return null;
    // A zone is a region with a letter behind it: `eu-central-1a`, `europe-west3-c`.
    const zoneless = code.replace(/(\d)-?[a-z]$/, '$1');
    const known = own(regions, provider);
    const city = known ? (own(known, code) ?? own(known, zoneless)) : undefined;
    const found =
        city ??
        code
            .split('-')
            .map((part) => own(cities, part.replace(/\d+$/, '')))
            .find(Boolean);
    if (!found) return { city: code, name: code };
    const [name, country] = found;
    // Singapore is both.
    return { city: name, name: name === countries[country] ? name : `${name}, ${countries[country]}`, country };
}
