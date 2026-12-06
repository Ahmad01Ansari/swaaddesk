import { useEffect, useState, type FormEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import { Building2, CheckCircle2, ExternalLink, Loader2, ShieldCheck } from 'lucide-react';
import { toast } from 'sonner';
import { api } from '@/lib/api';
import { Button, Input } from '@/components/ui';

export function OnboardingPage({ baseDomain }: { baseDomain: string }) {
  const [params] = useSearchParams();
  const invite = params.get('invite') ?? '';
  const [checking, setChecking] = useState(true);
  const [validError, setValidError] = useState<string | null>(null);
  const [plan, setPlan] = useState('standard');

  const [name, setName] = useState('');
  const [slug, setSlug] = useState('');
  const [slugOk, setSlugOk] = useState<boolean | null>(null);
  const [adminName, setAdminName] = useState('Administrator');
  const [adminEmail, setAdminEmail] = useState('');
  const [adminPassword, setAdminPassword] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [done, setDone] = useState<{ workspace_url: string; name: string; admin_email: string } | null>(null);

  useEffect(() => {
    if (!invite) {
      setValidError('Missing invitation token.');
      setChecking(false);
      return;
    }
    api
      .get('onboarding/validate', { params: { invite }, silent: true })
      .then((res) => {
        const d = res.data;
        if (d.email) setAdminEmail(d.email);
        if (d.intended_name) {
          setName(d.intended_name);
          const auto = d.intended_name
            .toLowerCase()
            .replace(/[^a-z0-9]+/g, '-')
            .replace(/^-|-$/g, '')
            .slice(0, 32);
          setSlug(auto);
        }
        if (d.plan) setPlan(d.plan);
      })
      .catch((err) => {
        setValidError(err?.response?.data?.message || 'Invalid or expired invitation link.');
      })
      .finally(() => setChecking(false));
  }, [invite]);

  const checkSlug = async (val: string) => {
    const clean = val.toLowerCase().replace(/[^a-z0-9-]/g, '');
    setSlug(clean);
    if (clean.length < 2) {
      setSlugOk(false);
      return;
    }
    try {
      const res = await api.get('onboarding/check-slug', { params: { slug: clean }, silent: true });
      setSlugOk(!!res.data.available);
    } catch {
      setSlugOk(null);
    }
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setSubmitting(true);
    try {
      const res = await api.post('onboarding/register', {
        invite,
        name,
        slug,
        admin_name: adminName,
        admin_email: adminEmail,
        admin_password: adminPassword,
      });
      setDone(res.data);
      toast.success('Workspace created!');
    } catch (err: any) {
      toast.error(err?.response?.data?.message || 'Could not create workspace');
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="flex min-h-screen items-center justify-center bg-slate-50 p-4 dark:bg-slate-950">
      <div className="w-full max-w-lg rounded-2xl border border-slate-200 bg-white p-8 shadow-sm dark:border-slate-800 dark:bg-slate-900">
        <div className="mb-6 flex items-center gap-3">
          <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-brand-600 text-white">
            <Building2 className="h-5 w-5" />
          </div>
          <div>
            <h1 className="text-xl font-bold text-slate-900 dark:text-white">Create Your Restaurant Workspace</h1>
            <p className="text-xs text-slate-500">Isolated database &amp; POS terminal for your organization</p>
          </div>
        </div>

        {checking ? (
          <div className="flex items-center justify-center py-12 text-slate-500">
            <Loader2 className="mr-2 h-5 w-5 animate-spin" /> Validating invitation...
          </div>
        ) : validError ? (
          <div className="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700 dark:border-red-900/50 dark:bg-red-950/30 dark:text-red-300">
            {validError}
          </div>
        ) : done ? (
          <div className="space-y-4 text-center">
            <CheckCircle2 className="mx-auto h-12 w-12 text-emerald-500" />
            <h2 className="text-lg font-semibold text-slate-900 dark:text-white">{done.name} is ready!</h2>
            <p className="text-sm text-slate-500">
              Your dedicated database has been provisioned. Sign in with <strong>{done.admin_email}</strong> to set up your menu and staff.
            </p>
            <a
              href={done.workspace_url}
              className="btn-primary inline-flex items-center gap-2"
            >
              Open Workspace <ExternalLink className="h-4 w-4" />
            </a>
          </div>
        ) : (
          <form onSubmit={submit} className="space-y-4">
            <div className="flex items-center gap-2 rounded-lg bg-slate-100 px-3 py-2 text-xs text-slate-600 dark:bg-slate-800 dark:text-slate-300">
              <ShieldCheck className="h-4 w-4 text-emerald-500" />
              Invitation verified · Plan: <strong className="capitalize">{plan}</strong>
            </div>
            <Input label="Restaurant / Hotel Name" required value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Grand Harbor Bistro" />
            <div>
              <Input
                label="Workspace Subdomain"
                required
                value={slug}
                onChange={(e) => checkSlug(e.target.value)}
                placeholder="grand-harbor"
                help={`Your URL: ${slug || 'your-name'}.${baseDomain}`}
              />
              {slugOk === true && <p className="mt-1 text-xs text-emerald-600">Subdomain is available</p>}
              {slugOk === false && <p className="mt-1 text-xs text-red-600">Subdomain is unavailable or invalid</p>}
            </div>
            <Input label="Admin Name" required value={adminName} onChange={(e) => setAdminName(e.target.value)} />
            <Input label="Admin Email" type="email" required value={adminEmail} onChange={(e) => setAdminEmail(e.target.value)} />
            <Input
              label="Password"
              type="password"
              required
              minLength={8}
              value={adminPassword}
              onChange={(e) => setAdminPassword(e.target.value)}
              help="Minimum 8 characters"
            />
            <Button type="submit" variant="primary" className="w-full" loading={submitting} disabled={slugOk === false}>
              Create Workspace &amp; Database
            </Button>
          </form>
        )}
      </div>
    </div>
  );
}
