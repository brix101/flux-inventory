import { useEffect, useState } from 'react';

const LOCAL_HOSTS = ['localhost', '127.0.0.1', '[::1]'];

/** Badge naming the active Tailwind breakpoint, shown only on this machine. `laravel dev` serves the
 * production build from `public/build`, so `import.meta.env.DEV` alone would hide it; the host check
 * keeps it off the deployed site. Measured after mount so the server render matches. */
export function TailwindIndicator() {
    const [local, setLocal] = useState(false);

    useEffect(() => {
        setLocal(import.meta.env.DEV || LOCAL_HOSTS.includes(window.location.hostname));
    }, []);

    if (!local) {
        return null;
    }

    return (
        <div
            aria-hidden
            className="pointer-events-none fixed bottom-1 left-1 z-50 flex size-6 items-center justify-center rounded-full bg-gray-800 p-3 font-mono text-xs text-white"
        >
            <div className="block sm:hidden">xs</div>
            <div className="hidden sm:block md:hidden">sm</div>
            <div className="hidden md:block lg:hidden">md</div>
            <div className="hidden lg:block xl:hidden">lg</div>
            <div className="hidden xl:block 2xl:hidden">xl</div>
            <div className="hidden 2xl:block">2xl</div>
        </div>
    );
}
