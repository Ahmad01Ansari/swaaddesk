import React, { useEffect, useState } from 'react';
import ReactDOM from 'react-dom/client';
import { BrowserRouter, RouterProvider } from 'react-router-dom';
import { Toaster } from 'sonner';
import './index.css';
import { api } from '@/lib/api';
import type { PlatformConfig } from '@/lib/types';
import { AppProviders } from '@/providers/AppProviders';
import { ConfirmProvider, FullScreenLoader } from '@/components/ui';
import { router } from '@/routes';
import { SuperPortal } from '@/pages/super/SuperPortal';
import { OnboardingPage } from '@/pages/onboarding/Onboarding';

function PlatformLanding({ cfg }: { cfg: PlatformConfig }) {
  const [slug, setSlug] = useState('');
  const port = window.location.port ? `:${window.location.port}` : '';
  const h = window.location.hostname;
  const onBaseDomain = h === cfg.base_domain || h.endsWith(`.${cfg.base_domain}`);
  const superUrl = onBaseDomain ? `${window.location.protocol}//${cfg.super_admin_domain}${port}` : '/super';
  const superLabel = onBaseDomain ? cfg.super_admin_domain : '/super';
  const goWorkspace = (e: React.FormEvent) => {
    e.preventDefault();
    const clean = slug.trim().toLowerCase().replace(/[^a-z0-9-]/g, '');
    if (!clean) return;
    if (onBaseDomain) {
      window.location.href = `${window.location.protocol}//${clean}.${cfg.base_domain}${port}`;
    } else {
      window.location.href = `${window.location.origin}/auth/login?tenant=${encodeURIComponent(clean)}`;
    }
  };
  return (
    <div className="flex min-h-screen items-center justify-center bg-slate-50 p-4 dark:bg-slate-950">
      <div className="w-full max-w-md space-y-5 rounded-2xl border border-slate-200 bg-white p-7 shadow-sm dark:border-slate-800 dark:bg-slate-900">
        <div>
          <img src="/images/fayvion/fayvion-horizontal-color.svg" alt="Fayvion AI" className="mb-3 h-7 dark:hidden" />
          <img src="/images/fayvion/fayvion-horizontal-dark.svg" alt="Fayvion AI" className="mb-3 hidden h-7 dark:block" />
          <h1 className="text-xl font-bold text-slate-900 dark:text-white">SwaadDesk</h1>
          <p className="mt-1 text-sm text-slate-500">Enter your workspace subdomain or open the Super Admin portal.</p>
        </div>
        <form onSubmit={goWorkspace} className="space-y-3">
          <input
            className="w-full rounded-lg border border-slate-300 px-3 py-2 text-sm dark:border-slate-700 dark:bg-slate-800"
            placeholder={`Workspace slug (e.g. hotel-a)`}
            value={slug}
            onChange={(e) => setSlug(e.target.value)}
          />
          <button type="submit" className="btn-primary w-full">
            Open Workspace
          </button>
        </form>
        <div className="border-t border-slate-200 pt-4 text-center dark:border-slate-800">
          <a href={superUrl} className="text-sm font-medium text-brand-600 hover:underline">
            Go to Super Admin Portal ({superLabel})
          </a>
        </div>
      </div>
    </div>
  );
}

function Root() {
  const [cfg, setCfg] = useState<PlatformConfig | null>(null);

  useEffect(() => {
    api
      .get<PlatformConfig>('platform-config', { silent: true })
      .then((r) => setCfg(r.data))
      .catch(() =>
        setCfg({
          saas_mode: false,
          host_mode: 'tenant',
          base_domain: 'localhost',
          super_admin_domain: 'admin.localhost',
          tenant_slug: null,
        }),
      );
  }, []);

  if (!cfg) return <FullScreenLoader />;

  if (cfg.saas_mode && window.location.pathname === '/onboarding') {
    return (
      <>
        <Toaster position="top-right" richColors />
        <BrowserRouter>
          <OnboardingPage baseDomain={cfg.base_domain} />
        </BrowserRouter>
      </>
    );
  }

  if (cfg.saas_mode && (cfg.host_mode === 'super' || window.location.pathname === '/super' || window.location.pathname.startsWith('/super/'))) {
    return (
      <>
        <Toaster position="top-right" richColors />
        <SuperPortal baseDomain={cfg.base_domain} />
      </>
    );
  }

  if (cfg.saas_mode && cfg.host_mode === 'platform') {
    return <PlatformLanding cfg={cfg} />;
  }

  return (
    <AppProviders>
      <ConfirmProvider>
        <RouterProvider router={router} />
      </ConfirmProvider>
    </AppProviders>
  );
}

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <Root />
  </React.StrictMode>,
);
