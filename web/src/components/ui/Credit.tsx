import clsx from 'clsx';
import { useT } from '@/providers/AppProviders';

export const DEVELOPER: string = 'Fayvion AI';
export const DEVELOPER_URL: string = 'https://www.fayvionai.com/';
export const SUPPORT_EMAIL: string = 'swaaddesk@fayvionai.com';

/** Small "Developed by" line shown in the sidebar and on the sign-in pages. */
export function Credit({ className }: { className?: string }) {
  const t = useT();
  if (!DEVELOPER) return null;
  return (
    <div className={clsx('space-y-0.5 text-[11px] leading-tight', className)}>
      <p>
        {t('Developed by')}{' '}
        <a
          href={DEVELOPER_URL}
          target="_blank"
          rel="noopener noreferrer"
          className="font-medium underline-offset-2 hover:underline"
        >
          {DEVELOPER}
        </a>
      </p>
      <p>
        <a href={`mailto:${SUPPORT_EMAIL}`} className="opacity-80 underline-offset-2 hover:opacity-100 hover:underline">
          {SUPPORT_EMAIL}
        </a>
      </p>
    </div>
  );
}
