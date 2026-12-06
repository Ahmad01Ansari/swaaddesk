import { useCallback, useEffect, useState, type FormEvent } from 'react';
import {
  Building2,
  CheckCircle2,
  Cog,
  Copy,
  ExternalLink,
  History,
  KeyRound,
  LayoutDashboard,
  Link2,
  LogOut,
  Mail,
  PauseCircle,
  PlayCircle,
  Plus,
  Search,
  SlidersHorizontal,
  Trash2,
} from 'lucide-react';
import { toast } from 'sonner';
import { api, clearToken, getToken, setToken, setUnauthorizedHandler } from '@/lib/api';
import { Badge, Button, Input, Modal, PageSkeleton, Skeleton } from '@/components/ui';

type SuperUser = { id: number; uuid: string; name: string; email: string };
type TenantRow = {
  id: number;
  uuid: string;
  slug: string;
  name: string;
  status: 'active' | 'suspended' | 'provisioning';
  db_name?: string;
  plan: string;
  admin_email: string | null;
  workspace_url: string;
  created_at: string | null;
};
type InviteRow = {
  uuid: string;
  email: string | null;
  intended_name: string | null;
  plan: string;
  max_uses: number;
  used_count: number;
  expires_at: string | null;
  created_at: string | null;
};
type AuditRow = {
  id: number;
  action: string;
  details: string | null;
  ip: string | null;
  admin_email: string | null;
  tenant_slug: string | null;
  created_at: string | null;
};

type Tab = 'dashboard' | 'tenants' | 'invites' | 'audit' | 'settings';

function copyText(text: string) {
  navigator.clipboard?.writeText(text).then(
    () => toast.success('Copied to clipboard'),
    () => window.prompt('Copy:', text),
  );
}

export function SuperPortal({ baseDomain }: { baseDomain: string }) {
  const [user, setUser] = useState<SuperUser | null>(null);
  const [loading, setLoading] = useState(true);
  const [tab, setTab] = useState<Tab>('dashboard');

  const checkSession = useCallback(async () => {
    if (!getToken()) {
      setUser(null);
      setLoading(false);
      return;
    }
    try {
      const res = await api.get('super/auth/me', { silent: true });
      setUser(res.data.user);
    } catch {
      clearToken();
      setUser(null);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    setUnauthorizedHandler(() => setUser(null));
    checkSession();
    return () => setUnauthorizedHandler(null);
  }, [checkSession]);

  if (loading) {
    return (
      <div className="min-h-screen bg-slate-950 p-6">
        <div className="mx-auto max-w-7xl">
          <PageSkeleton />
        </div>
      </div>
    );
  }

  if (!user) {
    return <SuperLogin onLogin={setUser} />;
  }

  const logout = async () => {
    try {
      await api.post('super/auth/logout', {});
    } catch {
      // ignore
    }
    clearToken();
    setUser(null);
  };

  const nav: { key: Tab; label: string; icon: typeof LayoutDashboard }[] = [
    { key: 'dashboard', label: 'Dashboard', icon: LayoutDashboard },
    { key: 'tenants', label: 'Organizations', icon: Building2 },
    { key: 'invites', label: 'Invites', icon: Link2 },
    { key: 'audit', label: 'Audit logs', icon: History },
    { key: 'settings', label: 'Settings & Team', icon: Cog },
  ];

  return (
    <div className="flex min-h-screen bg-slate-50 text-slate-900 dark:bg-slate-950 dark:text-slate-100">
      <aside className="flex w-64 shrink-0 flex-col border-r border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center gap-2.5 border-b border-slate-200 px-5 py-4 dark:border-slate-800">
          <img src="/images/fayvion/fayvion-symbol-color.svg" alt="Fayvion AI" className="h-9 w-9 shrink-0 rounded-xl object-contain" />
          <div>
            <p className="text-sm font-bold leading-tight">SwaadDesk</p>
            <p className="text-[11px] text-slate-500">
              Powered by{' '}
              <a href="https://www.fayvionai.com/" target="_blank" rel="noopener noreferrer" className="font-medium hover:underline">
                Fayvion AI
              </a>
            </p>
            <a href="mailto:swaaddesk@fayvionai.com" className="block text-[10px] text-slate-400 hover:underline">
              swaaddesk@fayvionai.com
            </a>
          </div>
        </div>

        <nav className="flex-1 space-y-1 p-3">
          {nav.map((item) => {
            const Icon = item.icon;
            const active = tab === item.key;
            return (
              <button
                key={item.key}
                onClick={() => setTab(item.key)}
                className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-sm font-medium transition ${
                  active
                    ? 'bg-brand-50 text-brand-700 dark:bg-brand-950/50 dark:text-brand-300'
                    : 'text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800'
                }`}
              >
                <Icon className="h-4 w-4" />
                {item.label}
              </button>
            );
          })}
        </nav>

        <div className="border-t border-slate-200 p-3 dark:border-slate-800">
          <div className="mb-2 px-2">
            <p className="truncate text-xs font-semibold">{user.name}</p>
            <p className="truncate text-[11px] text-slate-500">{user.email}</p>
          </div>
          <Button variant="ghost" className="w-full justify-start text-red-600" icon={<LogOut className="h-4 w-4" />} onClick={logout}>
            Sign out
          </Button>
        </div>
      </aside>

      <main className="flex-1 overflow-y-auto p-6 lg:p-8">
        {tab === 'dashboard' && <DashboardView onOpenTenants={() => setTab('tenants')} />}
        {tab === 'tenants' && <TenantsView baseDomain={baseDomain} />}
        {tab === 'invites' && <InvitesView />}
        {tab === 'audit' && <AuditView />}
        {tab === 'settings' && <SuperSettingsView currentUser={user} />}
      </main>
    </div>
  );
}

function SuperLogin({ onLogin }: { onLogin: (u: SuperUser) => void }) {
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const res = await api.post('super/auth/login', { email, password }, { skipAuthRedirect: true });
      setToken(res.data.token);
      onLogin(res.data.user);
      toast.success('Signed in to Super Admin');
    } catch (err: any) {
      toast.error(err?.response?.data?.message || 'Sign in failed');
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex min-h-screen items-center justify-center bg-slate-950 p-4 text-white">
      <form onSubmit={submit} className="w-full max-w-sm space-y-4 rounded-2xl border border-slate-800 bg-slate-900 p-7 shadow-xl">
        <div className="flex items-center gap-3">
          <img src="/images/fayvion/fayvion-symbol-color.svg" alt="Fayvion AI" className="h-10 w-10 shrink-0 rounded-xl object-contain" />
          <div>
            <h1 className="text-lg font-bold">SwaadDesk · Super Admin</h1>
            <p className="text-xs text-slate-400">
              Powered by{' '}
              <a href="https://www.fayvionai.com/" target="_blank" rel="noopener noreferrer" className="text-slate-300 hover:underline">
                Fayvion AI
              </a>{' '}
              ·{' '}
              <a href="mailto:swaaddesk@fayvionai.com" className="text-slate-300 hover:underline">
                swaaddesk@fayvionai.com
              </a>
            </p>
          </div>
        </div>
        <Input label="Email" type="email" required value={email} onChange={(e) => setEmail(e.target.value)} />
        <Input label="Password" type="password" required value={password} onChange={(e) => setPassword(e.target.value)} />
        <Button type="submit" variant="primary" className="w-full" loading={busy}>
          Sign In
        </Button>
      </form>
    </div>
  );
}

function DashboardView({ onOpenTenants }: { onOpenTenants: () => void }) {
  const [data, setData] = useState<{
    counts: { total_tenants: number; active_tenants: number; suspended_tenants: number; active_invites: number };
    plans?: Record<string, number>;
    recent_tenants: TenantRow[];
  } | null>(null);

  useEffect(() => {
    api.get('super/dashboard').then((r) => setData(r.data));
  }, []);

  if (!data) return <PageSkeleton />;

  const cards = [
    { label: 'Total Organizations', value: data.counts.total_tenants, tone: 'text-slate-900 dark:text-white' },
    { label: 'Active Workspaces', value: data.counts.active_tenants, tone: 'text-emerald-600' },
    { label: 'Suspended', value: data.counts.suspended_tenants, tone: 'text-red-600' },
    { label: 'Active Invites', value: data.counts.active_invites, tone: 'text-brand-600' },
  ];

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-2xl font-bold">Platform Overview</h1>
          <p className="text-sm text-slate-500">All customer workspaces and isolated databases</p>
        </div>
        <Button variant="primary" onClick={onOpenTenants}>
          Manage Organizations
        </Button>
      </div>

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        {cards.map((c) => (
          <div key={c.label} className="rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
            <p className="text-xs font-medium text-slate-500">{c.label}</p>
            <p className={`mt-2 text-3xl font-bold ${c.tone}`}>{c.value}</p>
          </div>
        ))}
      </div>

      {data.plans && Object.keys(data.plans).length > 0 && (
        <div className="flex flex-wrap items-center gap-2 rounded-xl border border-slate-200 bg-white px-5 py-3 dark:border-slate-800 dark:bg-slate-900">
          <span className="text-xs font-semibold uppercase tracking-wide text-slate-500 mr-2">Plans:</span>
          {Object.entries(data.plans).map(([planName, count]) => (
            <Badge key={planName} tone="blue">
              {planName}: {count}
            </Badge>
          ))}
        </div>
      )}

      <div className="rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
        <h2 className="mb-4 text-sm font-semibold">Recent Organizations</h2>
        {data.recent_tenants.length === 0 ? (
          <p className="text-sm text-slate-500">No organizations provisioned yet.</p>
        ) : (
          <div className="divide-y divide-slate-100 dark:divide-slate-800">
            {data.recent_tenants.map((t) => (
              <div key={t.uuid} className="flex items-center justify-between py-3">
                <div>
                  <p className="font-medium">{t.name}</p>
                  <p className="text-xs text-slate-500">
                    {t.slug} · {t.admin_email}
                  </p>
                </div>
                <div className="flex items-center gap-3">
                  <Badge tone={t.status === 'active' ? 'green' : 'red'}>{t.status}</Badge>
                  <a href={t.workspace_url} target="_blank" rel="noreferrer" className="text-xs font-medium text-brand-600 hover:underline">
                    Open <ExternalLink className="inline h-3 w-3" />
                  </a>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function TenantsView({ baseDomain }: { baseDomain: string }) {
  const [items, setItems] = useState<TenantRow[]>([]);
  const [search, setSearch] = useState('');
  const [open, setOpen] = useState(false);
  const [manageUuid, setManageUuid] = useState<string | null>(null);
  const [createdInfo, setCreatedInfo] = useState<{
    name: string;
    workspace_url: string;
    admin_email: string;
    temporary_password: string;
    email_sent: boolean;
  } | null>(null);

  const [name, setName] = useState('');
  const [slug, setSlug] = useState('');
  const [adminName, setAdminName] = useState('Administrator');
  const [adminEmail, setAdminEmail] = useState('');
  const [plan, setPlan] = useState('standard');
  const [sendEmail, setSendEmail] = useState(true);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    const res = await api.get('super/tenants', { params: { search: search || undefined } });
    setItems(res.data.items ?? []);
  }, [search]);

  useEffect(() => {
    load();
  }, [load]);

  const createOrg = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const res = await api.post('super/tenants', {
        name,
        slug,
        admin_name: adminName,
        admin_email: adminEmail,
        plan,
        send_email: sendEmail,
      });
      setCreatedInfo({
        name: res.data.tenant.name,
        workspace_url: res.data.tenant.workspace_url,
        admin_email: res.data.tenant.admin_email,
        temporary_password: res.data.temporary_password,
        email_sent: !!res.data.email_sent,
      });
      setOpen(false);
      setName('');
      setSlug('');
      setAdminEmail('');
      load();
      toast.success('Organization provisioned');
    } catch (err: any) {
      toast.error(err?.response?.data?.message || 'Failed to provision organization');
    } finally {
      setBusy(false);
    }
  };

  const toggleStatus = async (t: TenantRow) => {
    const next = t.status === 'active' ? 'suspended' : 'active';
    await api.post(`super/tenants/${t.uuid}/status`, { status: next });
    toast.success(`Workspace ${next}`);
    load();
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-2xl font-bold">Organizations &amp; Workspaces</h1>
          <p className="text-sm text-slate-500">Each organization has its own isolated MariaDB database and storage</p>
        </div>
        <Button variant="primary" icon={<Plus className="h-4 w-4" />} onClick={() => setOpen(true)}>
          Create Organization
        </Button>
      </div>

      <div className="max-w-sm">
        <Input
          placeholder="Search name, slug, or email..."
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
      </div>

      <div className="overflow-hidden rounded-xl border border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs uppercase text-slate-500 dark:border-slate-800 dark:bg-slate-800/50">
            <tr>
              <th className="px-4 py-3">Organization</th>
              <th className="px-4 py-3">Database</th>
              <th className="px-4 py-3">Admin Email</th>
              <th className="px-4 py-3">Status</th>
              <th className="px-4 py-3 text-right">Actions</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
            {items.map((t) => (
              <tr key={t.uuid}>
                <td className="px-4 py-3">
                  <p className="font-semibold">{t.name}</p>
                  <p className="text-xs text-slate-500">{t.slug}</p>
                </td>
                <td className="px-4 py-3 font-mono text-xs text-slate-500">{t.db_name}</td>
                <td className="px-4 py-3 text-xs">{t.admin_email ?? '—'}</td>
                <td className="px-4 py-3">
                  <Badge tone={t.status === 'active' ? 'green' : 'red'}>{t.status}</Badge>
                </td>
                <td className="px-4 py-3">
                  <div className="flex justify-end gap-2">
                    <a
                      href={t.workspace_url}
                      target="_blank"
                      rel="noreferrer"
                      className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                    >
                      Open <ExternalLink className="h-3 w-3" />
                    </a>
                    <Button
                      size="sm"
                      variant="secondary"
                      icon={<SlidersHorizontal className="h-3.5 w-3.5" />}
                      onClick={() => setManageUuid(t.uuid)}
                    >
                      Manage
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      icon={t.status === 'active' ? <PauseCircle className="h-4 w-4 text-amber-600" /> : <PlayCircle className="h-4 w-4 text-emerald-600" />}
                      onClick={() => toggleStatus(t)}
                    >
                      {t.status === 'active' ? 'Suspend' : 'Activate'}
                    </Button>
                  </div>
                </td>
              </tr>
            ))}
            {items.length === 0 && (
              <tr>
                <td colSpan={5} className="px-4 py-8 text-center text-slate-500">
                  No organizations found.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>

      <Modal open={open} onClose={() => setOpen(false)} title="Create Organization Workspace">
        <form onSubmit={createOrg} className="space-y-4">
          <Input
            label="Organization / Restaurant Name"
            required
            value={name}
            onChange={(e) => {
              setName(e.target.value);
              if (!slug) {
                setSlug(e.target.value.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0, 32));
              }
            }}
          />
          <Input
            label="Workspace Slug"
            required
            value={slug}
            onChange={(e) => setSlug(e.target.value.toLowerCase().replace(/[^a-z0-9-]/g, ''))}
            help={`URL: ${slug || 'slug'}.${baseDomain}`}
          />
          <Input label="Admin Name" required value={adminName} onChange={(e) => setAdminName(e.target.value)} />
          <Input label="Admin Email" type="email" required value={adminEmail} onChange={(e) => setAdminEmail(e.target.value)} />
          <Input label="Plan" value={plan} onChange={(e) => setPlan(e.target.value)} />
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" checked={sendEmail} onChange={(e) => setSendEmail(e.target.checked)} />
            Email workspace link &amp; temporary password to admin
          </label>
          <div className="flex justify-end gap-2 pt-2">
            <Button type="button" variant="ghost" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" variant="primary" loading={busy}>
              Provision Workspace
            </Button>
          </div>
        </form>
      </Modal>

      <Modal open={!!createdInfo} onClose={() => setCreatedInfo(null)} title="Workspace Provisioned">
        {createdInfo && (
          <div className="space-y-3 text-sm">
            <div className="flex items-center gap-2 text-emerald-600">
              <CheckCircle2 className="h-5 w-5" />
              <span className="font-semibold">{createdInfo.name} is live!</span>
            </div>
            <p className="text-xs text-slate-500">
              {createdInfo.email_sent
                ? `An invitation email was sent to ${createdInfo.admin_email}.`
                : 'Platform SMTP is not configured locally; share these credentials with the Organization Admin:'}
            </p>
            <div className="space-y-2 rounded-xl bg-slate-100 p-3 font-mono text-xs dark:bg-slate-800">
              <div>URL: {createdInfo.workspace_url}</div>
              <div>Email: {createdInfo.admin_email}</div>
              <div>Temp Password: {createdInfo.temporary_password}</div>
            </div>
            <div className="flex justify-end gap-2">
              <Button
                icon={<Copy className="h-4 w-4" />}
                onClick={() =>
                  copyText(`Workspace: ${createdInfo.workspace_url}\nEmail: ${createdInfo.admin_email}\nPassword: ${createdInfo.temporary_password}`)
                }
              >
                Copy Credentials
              </Button>
              <Button variant="primary" onClick={() => setCreatedInfo(null)}>
                Done
              </Button>
            </div>
          </div>
        )}
      </Modal>

      {manageUuid && (
        <ManageTenantModal
          uuid={manageUuid}
          onClose={() => setManageUuid(null)}
          onChanged={() => load()}
        />
      )}
    </div>
  );
}

function InvitesView() {
  const [items, setItems] = useState<InviteRow[]>([]);
  const [open, setOpen] = useState(false);
  const [manageUuid, setManageUuid] = useState<string | null>(null);
  const [email, setEmail] = useState('');
  const [intendedName, setIntendedName] = useState('');
  const [expiresHours, setExpiresHours] = useState('72');
  const [inviteUrl, setInviteUrl] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    const res = await api.get('super/invites');
    setItems(res.data.items ?? []);
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  const createInvite = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      const res = await api.post('super/invites', {
        email: email || undefined,
        intended_name: intendedName || undefined,
        expires_hours: Number(expiresHours) || 72,
        send_email: !!email,
      });
      setInviteUrl(res.data.invite_url);
      setOpen(false);
      setEmail('');
      setIntendedName('');
      load();
      toast.success('Invite link generated');
    } catch (err: any) {
      toast.error(err?.response?.data?.message || 'Failed to create invite');
    } finally {
      setBusy(false);
    }
  };

  const revoke = async (uuid: string) => {
    await api.delete(`super/invites/${uuid}`);
    toast.success('Invite revoked');
    load();
  };

  return (
    <div className="space-y-5">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-2xl font-bold">Workspace Invitations</h1>
          <p className="text-sm text-slate-500">Send self-service onboarding links to new restaurants &amp; hotels</p>
        </div>
        <Button variant="primary" icon={<Plus className="h-4 w-4" />} onClick={() => setOpen(true)}>
          Generate Invite Link
        </Button>
      </div>

      {inviteUrl && (
        <div className="flex items-center justify-between gap-3 rounded-xl border border-emerald-200 bg-emerald-50 p-4 text-sm dark:border-emerald-900/50 dark:bg-emerald-950/30">
          <span className="truncate font-mono text-xs">{inviteUrl}</span>
          <Button size="sm" icon={<Copy className="h-3.5 w-3.5" />} onClick={() => copyText(inviteUrl)}>
            Copy Link
          </Button>
        </div>
      )}

      <div className="overflow-hidden rounded-xl border border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs uppercase text-slate-500 dark:border-slate-800 dark:bg-slate-800/50">
            <tr>
              <th className="px-4 py-3">Intended Organization</th>
              <th className="px-4 py-3">Email</th>
              <th className="px-4 py-3">Uses</th>
              <th className="px-4 py-3">Expires</th>
              <th className="px-4 py-3 text-right">Actions</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
            {items.map((inv) => (
              <tr key={inv.uuid}>
                <td className="px-4 py-3 font-medium">{inv.intended_name ?? 'Any organization'}</td>
                <td className="px-4 py-3 text-xs">{inv.email ?? '—'}</td>
                <td className="px-4 py-3 text-xs">
                  {inv.used_count} / {inv.max_uses}
                </td>
                <td className="px-4 py-3 text-xs text-slate-500">{inv.expires_at ?? 'Never'}</td>
                <td className="px-4 py-3 text-right">
                  <Button size="sm" variant="ghost" icon={<Trash2 className="h-4 w-4 text-red-600" />} onClick={() => revoke(inv.uuid)}>
                    Revoke
                  </Button>
                </td>
              </tr>
            ))}
            {items.length === 0 && (
              <tr>
                <td colSpan={5} className="px-4 py-8 text-center text-slate-500">
                  No invites generated yet.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>

      <Modal open={open} onClose={() => setOpen(false)} title="Generate Onboarding Invite">
        <form onSubmit={createInvite} className="space-y-4">
          <Input label="Intended Organization Name (optional)" value={intendedName} onChange={(e) => setIntendedName(e.target.value)} />
          <Input label="Recipient Email (optional)" type="email" value={email} onChange={(e) => setEmail(e.target.value)} help="If set and platform SMTP is configured, the link is emailed automatically." />
          <Input label="Expires in (hours)" type="number" min={1} max={720} value={expiresHours} onChange={(e) => setExpiresHours(e.target.value)} />
          <div className="flex justify-end gap-2 pt-2">
            <Button type="button" variant="ghost" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" variant="primary" loading={busy}>
              Create Invite
            </Button>
          </div>
        </form>
      </Modal>
    </div>
  );
}

function AuditView() {
  const [items, setItems] = useState<AuditRow[]>([]);
  useEffect(() => {
    api.get('super/audit-logs').then((r) => setItems(r.data.items ?? []));
  }, []);

  return (
    <div className="space-y-5">
      <div>
        <h1 className="text-2xl font-bold">Platform Audit Logs</h1>
        <p className="text-sm text-slate-500">Recent Super Admin &amp; workspace provisioning events</p>
      </div>
      <div className="overflow-hidden rounded-xl border border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900">
        <table className="w-full text-left text-sm">
          <thead className="border-b border-slate-200 bg-slate-50 text-xs uppercase text-slate-500 dark:border-slate-800 dark:bg-slate-800/50">
            <tr>
              <th className="px-4 py-3">Action</th>
              <th className="px-4 py-3">Tenant</th>
              <th className="px-4 py-3">Details</th>
              <th className="px-4 py-3">Actor</th>
              <th className="px-4 py-3">Time</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
            {items.map((l) => (
              <tr key={l.id}>
                <td className="px-4 py-3 font-mono text-xs font-semibold">{l.action}</td>
                <td className="px-4 py-3 text-xs">{l.tenant_slug ?? '—'}</td>
                <td className="px-4 py-3 text-xs text-slate-500">{l.details ?? '—'}</td>
                <td className="px-4 py-3 text-xs">{l.admin_email ?? 'Onboarding'}</td>
                <td className="px-4 py-3 text-xs text-slate-500">{l.created_at}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function ManageTenantModal({ uuid, onClose, onChanged }: { uuid: string; onClose: () => void; onChanged: () => void }) {
  const [loading, setLoading] = useState(true);
  const [tenant, setTenant] = useState<TenantRow | null>(null);
  const [stats, setStats] = useState<{
    users_count: number;
    food_items_count: number;
    tables_count: number;
    orders_count: number;
    total_revenue: number;
    currency_symbol: string;
    last_order_at: string | null;
  } | null>(null);

  const [name, setName] = useState('');
  const [plan, setPlan] = useState('starter');
  const [adminEmail, setAdminEmail] = useState('');
  const [saving, setSaving] = useState(false);

  const [resetBusy, setResetBusy] = useState(false);
  const [resetResult, setResetResult] = useState<{ email: string; password: string } | null>(null);

  const [confirmSlug, setConfirmSlug] = useState('');
  const [deleting, setDeleting] = useState(false);

  useEffect(() => {
    setLoading(true);
    api
      .get(`super/tenants/${uuid}`)
      .then((r) => {
        setTenant(r.data.tenant);
        setStats(r.data.stats);
        setName(r.data.tenant.name ?? '');
        setPlan(r.data.tenant.plan ?? 'starter');
        setAdminEmail(r.data.tenant.admin_email ?? '');
      })
      .finally(() => setLoading(false));
  }, [uuid]);

  const saveEdit = async (e: FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await api.patch(`super/tenants/${uuid}`, { name, plan, admin_email: adminEmail });
      toast.success('Organization updated');
      onChanged();
    } catch {
      // handled
    } finally {
      setSaving(false);
    }
  };

  const resetPassword = async () => {
    setResetBusy(true);
    try {
      const res = await api.post(`super/tenants/${uuid}/reset-admin-password`, { send_email: false });
      setResetResult({ email: res.data.admin_email, password: res.data.temporary_password });
      toast.success('Admin password reset');
    } catch {
      // handled
    } finally {
      setResetBusy(false);
    }
  };

  const deleteOrg = async () => {
    if (!tenant || confirmSlug !== tenant.slug) return;
    setDeleting(true);
    try {
      await api.delete(`super/tenants/${uuid}`);
      toast.success('Organization permanently deleted');
      onChanged();
      onClose();
    } catch {
      // handled
    } finally {
      setDeleting(false);
    }
  };

  return (
    <Modal open onClose={onClose} title={tenant ? `Manage ${tenant.name}` : 'Organization Details'} size="lg">
      {loading || !tenant ? (
        <div className="space-y-6 py-2">
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-5">
            {Array.from({ length: 5 }).map((_, i) => (
              <Skeleton key={i} className="h-16 w-full rounded-lg" />
            ))}
          </div>
          <div className="space-y-3">
            <Skeleton className="h-10 w-full" />
            <Skeleton className="h-10 w-full" />
            <Skeleton className="h-24 w-full" />
          </div>
        </div>
      ) : (
        <div className="space-y-6">
          {stats && (
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-5">
              <div className="rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                <p className="text-[11px] text-slate-500">Staff</p>
                <p className="text-lg font-bold">{stats.users_count}</p>
              </div>
              <div className="rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                <p className="text-[11px] text-slate-500">Menu Items</p>
                <p className="text-lg font-bold">{stats.food_items_count}</p>
              </div>
              <div className="rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                <p className="text-[11px] text-slate-500">Tables</p>
                <p className="text-lg font-bold">{stats.tables_count}</p>
              </div>
              <div className="rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                <p className="text-[11px] text-slate-500">Orders</p>
                <p className="text-lg font-bold">{stats.orders_count}</p>
              </div>
              <div className="rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                <p className="text-[11px] text-slate-500">Revenue</p>
                <p className="text-lg font-bold tabular-nums">{stats.currency_symbol}{stats.total_revenue.toFixed(2)}</p>
              </div>
            </div>
          )}

          <form onSubmit={saveEdit} className="space-y-3 rounded-xl border border-slate-200 p-4 dark:border-slate-800">
            <h3 className="text-sm font-semibold">Edit Organization &amp; Plan</h3>
            <div className="grid gap-3 sm:grid-cols-3">
              <Input label="Name" value={name} onChange={(e) => setName(e.target.value)} required />
              <div>
                <label className="mb-1 block text-xs font-medium text-slate-600 dark:text-slate-300">Plan</label>
                <select
                  value={plan}
                  onChange={(e) => setPlan(e.target.value)}
                  className="w-full rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm dark:border-slate-700 dark:bg-slate-900"
                >
                  <option value="starter">Starter</option>
                  <option value="pro">Pro</option>
                  <option value="enterprise">Enterprise</option>
                </select>
              </div>
              <Input label="Admin Email" type="email" value={adminEmail} onChange={(e) => setAdminEmail(e.target.value)} />
            </div>
            <Button type="submit" variant="primary" size="sm" loading={saving}>Save Changes</Button>
          </form>

          <div className="space-y-3 rounded-xl border border-slate-200 p-4 dark:border-slate-800">
            <div className="flex items-center justify-between gap-2">
              <div>
                <h3 className="text-sm font-semibold">Reset Workspace Admin Password</h3>
                <p className="text-xs text-slate-500">Generates a new temporary password for the primary Admin user.</p>
              </div>
              <Button size="sm" variant="secondary" icon={<KeyRound className="h-4 w-4" />} loading={resetBusy} onClick={resetPassword}>
                Reset Password
              </Button>
            </div>
            {resetResult && (
              <div className="flex items-center justify-between rounded-lg bg-emerald-50 p-3 text-xs text-emerald-900 dark:bg-emerald-950/40 dark:text-emerald-200">
                <span>
                  Email: <strong>{resetResult.email}</strong> · Temp Password: <code>{resetResult.password}</code>
                </span>
                <Button size="sm" variant="ghost" icon={<Copy className="h-3.5 w-3.5" />} onClick={() => copyText(resetResult.password)}>
                  Copy
                </Button>
              </div>
            )}
          </div>

          <div className="space-y-3 rounded-xl border border-red-200 bg-red-50/40 p-4 dark:border-red-900/60 dark:bg-red-950/20">
            <h3 className="text-sm font-semibold text-red-700 dark:text-red-300">Danger Zone — Delete Organization</h3>
            <p className="text-xs text-slate-600 dark:text-slate-400">
              Type <code>{tenant.slug}</code> to permanently drop its database and delete all workspace files.
            </p>
            <div className="flex flex-wrap items-center gap-2">
              <Input
                aria-label="Confirm slug"
                placeholder={tenant.slug}
                value={confirmSlug}
                onChange={(e) => setConfirmSlug(e.target.value)}
                wrapperClassName="w-48"
              />
              <Button
                size="sm"
                variant="danger"
                icon={<Trash2 className="h-4 w-4" />}
                disabled={confirmSlug !== tenant.slug}
                loading={deleting}
                onClick={deleteOrg}
              >
                Delete Permanently
              </Button>
            </div>
          </div>
        </div>
      )}
    </Modal>
  );
}

function SuperSettingsView({ currentUser }: { currentUser: SuperUser }) {
  const [curPw, setCurPw] = useState('');
  const [newPw, setNewPw] = useState('');
  const [pwBusy, setPwBusy] = useState(false);

  const [admins, setAdmins] = useState<{ uuid: string; name: string; email: string; is_active: boolean }[]>([]);
  const [aName, setAName] = useState('');
  const [aEmail, setAEmail] = useState('');
  const [aPw, setAPw] = useState('');
  const [aBusy, setABusy] = useState(false);

  const [smtp, setSmtp] = useState<{ configured: boolean; host?: string | null; port?: number; from?: string | null } | null>(null);
  const [testTo, setTestTo] = useState(currentUser.email);
  const [testBusy, setTestBusy] = useState(false);

  const loadAll = useCallback(() => {
    api.get('super/admins').then((r) => setAdmins(r.data.items ?? []));
    api.get('super/smtp-status').then((r) => setSmtp(r.data));
  }, []);

  useEffect(() => {
    loadAll();
  }, [loadAll]);

  const changePassword = async (e: FormEvent) => {
    e.preventDefault();
    setPwBusy(true);
    try {
      await api.post('super/auth/change-password', { current_password: curPw, new_password: newPw });
      toast.success('Super admin password updated');
      setCurPw('');
      setNewPw('');
    } catch {
      // handled
    } finally {
      setPwBusy(false);
    }
  };

  const addAdmin = async (e: FormEvent) => {
    e.preventDefault();
    setABusy(true);
    try {
      await api.post('super/admins', { name: aName, email: aEmail, password: aPw });
      toast.success('Super admin added');
      setAName('');
      setAEmail('');
      setAPw('');
      loadAll();
    } catch {
      // handled
    } finally {
      setABusy(false);
    }
  };

  const toggleAdmin = async (uuid: string) => {
    try {
      await api.post(`super/admins/${uuid}/toggle`, {});
      toast.success('Super admin status updated');
      loadAll();
    } catch {
      // handled
    }
  };

  const sendTestEmail = async () => {
    setTestBusy(true);
    try {
      const r = await api.post('super/test-email', { to: testTo });
      toast.success(r.data.message);
    } catch {
      // handled
    } finally {
      setTestBusy(false);
    }
  };

  return (
    <div className="space-y-6 max-w-4xl">
      <div>
        <h1 className="text-2xl font-bold">Platform Settings &amp; Team</h1>
        <p className="text-sm text-slate-500">Manage Super Admin accounts, security, and platform SMTP mail</p>
      </div>

      <form onSubmit={changePassword} className="space-y-4 rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
        <h2 className="text-sm font-semibold">Change My Password</h2>
        <div className="grid gap-3 sm:grid-cols-2">
          <Input label="Current Password" type="password" required value={curPw} onChange={(e) => setCurPw(e.target.value)} />
          <Input label="New Password (min 8 chars)" type="password" required minLength={8} value={newPw} onChange={(e) => setNewPw(e.target.value)} />
        </div>
        <Button type="submit" variant="primary" size="sm" loading={pwBusy}>Update Password</Button>
      </form>

      <div className="space-y-4 rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-sm font-semibold">Platform SMTP Mailer</h2>
            <p className="text-xs text-slate-500">
              {smtp?.configured ? `Configured (${smtp.host}:${smtp.port} · from ${smtp.from})` : 'Not configured in .env'}
            </p>
          </div>
          <Badge tone={smtp?.configured ? 'green' : 'amber'}>{smtp?.configured ? 'Configured' : 'Not Configured'}</Badge>
        </div>
        <div className="flex flex-wrap items-end gap-2">
          <Input label="Send Test Email To" type="email" value={testTo} onChange={(e) => setTestTo(e.target.value)} wrapperClassName="w-72" />
          <Button variant="secondary" size="sm" icon={<Mail className="h-4 w-4" />} loading={testBusy} onClick={sendTestEmail}>
            Send Test Email
          </Button>
        </div>
      </div>

      <div className="space-y-4 rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
        <h2 className="text-sm font-semibold">Super Admin Team</h2>
        <div className="divide-y divide-slate-100 dark:divide-slate-800">
          {admins.map((a) => (
            <div key={a.uuid} className="flex items-center justify-between py-2.5 text-sm">
              <div>
                <p className="font-medium">{a.name} {a.uuid === currentUser.uuid && <Badge tone="purple" className="ms-1">You</Badge>}</p>
                <p className="text-xs text-slate-500">{a.email}</p>
              </div>
              <div className="flex items-center gap-2">
                <Badge tone={a.is_active ? 'green' : 'red'}>{a.is_active ? 'Active' : 'Disabled'}</Badge>
                {a.uuid !== currentUser.uuid && (
                  <Button size="sm" variant="ghost" onClick={() => toggleAdmin(a.uuid)}>
                    {a.is_active ? 'Disable' : 'Enable'}
                  </Button>
                )}
              </div>
            </div>
          ))}
        </div>

        <form onSubmit={addAdmin} className="grid gap-3 border-t border-slate-200 pt-4 dark:border-slate-800 sm:grid-cols-3">
          <Input label="Name" required value={aName} onChange={(e) => setAName(e.target.value)} />
          <Input label="Email" type="email" required value={aEmail} onChange={(e) => setAEmail(e.target.value)} />
          <Input label="Password (min 8)" type="password" required minLength={8} value={aPw} onChange={(e) => setAPw(e.target.value)} />
          <div className="sm:col-span-3">
            <Button type="submit" variant="secondary" size="sm" icon={<Plus className="h-4 w-4" />} loading={aBusy}>Add Super Admin</Button>
          </div>
        </form>
      </div>
    </div>
  );
}
