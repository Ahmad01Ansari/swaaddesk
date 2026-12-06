import { useState } from 'react';
import { Copy, Mail } from 'lucide-react';
import { toast } from 'sonner';
import { CrudPage } from '@/components/crud/CrudPage';
import { useAuth, useConfig, useT } from '@/providers/AppProviders';
import { Badge, Button, Modal, Select } from '@/components/ui';
import { api } from '@/lib/api';
import type { User } from '@/lib/types';
import { Thumb, useList } from '@/components/catalog/shared';

const avatarOf = (u: Pick<User, 'avatar' | 'gravatar'>) => (u.avatar && u.avatar !== 'gravatar' ? u.avatar : u.gravatar ?? null);

export default function Users() {
  const t = useT();
  const { money } = useConfig();
  const { can, user: me } = useAuth();
  const allowed = can('manage_users');
  const [role, setRole] = useState('');
  const [inviteInfo, setInviteInfo] = useState<{ email: string; password: string; sent: boolean } | null>(null);
  const roles = useList<{ id: number; name: string }>('admin/users/user/roles', { enabled: allowed });

  const resendInvite = async (r: User) => {
    try {
      const res = await api.post(`admin/users/${r.id}/resend-invite`, {});
      setInviteInfo({
        email: r.email,
        password: res.data.temporary_password,
        sent: !!res.data.email_sent,
      });
      toast.success(res.data.email_sent ? t('Invitation email sent.') : t('Temporary password generated.'));
    } catch {
      // handled by interceptor
    }
  };

  return (
    <>
      <CrudPage<User>
        title="Users"
        singular="User"
        description="Staff accounts and the role that controls what each one can access. Manage your own account from the account page."
        url="admin/users"
        permission="manage_users"
        canCreate={allowed}
        canEdit={allowed}
        canDelete={allowed}
        // The show endpoint refuses your own user (same rule as the old UI).
        showUrl={(r) => `admin/users/${r.id}`}
        filterValues={{ role: role || undefined }}
        filters={
          <Select
            aria-label={t('Role')}
            wrapperClassName="w-full sm:w-48"
            options={roles.items.map((r) => ({ value: r.id, label: r.name }))}
            placeholder={t('All roles')}
            value={role}
            onChange={(e) => setRole(e.target.value)}
          />
        }
        fields={[
          { name: 'name', label: 'Name', required: true, full: true },
          { name: 'email', label: 'Email', type: 'email', required: true, full: true },
          {
            name: 'send_invite',
            label: 'Send invitation email',
            type: 'switch',
            createOnly: true,
            defaultValue: true,
            help: 'Generates a temporary password and emails the workspace login & role',
            full: true,
          },
          {
            name: 'password',
            label: 'Password',
            type: 'password',
            createOnly: true,
            help: 'Minimum 6 characters (optional when sending an invitation email)',
            full: true,
          },
          {
            name: 'role_id',
            label: 'Role',
            type: 'select',
            required: true,
            optionsUrl: 'admin/users/user/roles',
            full: true,
          },
          { name: 'status', label: 'Active', type: 'switch', defaultValue: true, help: 'Inactive users cannot sign in' },
          {
            name: 'salary_type',
            label: 'Salary type',
            type: 'select',
            defaultValue: 'monthly',
            options: [
              { value: 'monthly', label: 'Monthly salary' },
              { value: 'daily', label: 'Daily rate' },
            ],
          },
          { name: 'salary_amount', label: 'Salary amount', type: 'number', defaultValue: 0, help: 'Used to auto-calculate daily labor cost' },
          { name: 'working_days_per_month', label: 'Working days / month', type: 'number', defaultValue: 26 },
        ]}
        toForm={(r) => ({
          id: r.id,
          name: r.name ?? '',
          email: r.email ?? '',
          role_id: r.role_id ?? r.role?.id ?? '',
          status: !!r.status,
          salary_type: r.salary_type ?? 'monthly',
          salary_amount: r.salary_amount ?? 0,
          working_days_per_month: r.working_days_per_month ?? 26,
        })}
        toPayload={(v, editing) => {
          const p: Record<string, any> = {
            name: v.name,
            email: v.email,
            role_id: v.role_id,
            status: !!v.status,
            salary_type: v.salary_type || 'monthly',
            salary_amount: Number(v.salary_amount) || 0,
            working_days_per_month: Number(v.working_days_per_month) || 26,
          };
          if (editing) {
            p.id = v.id;
          } else {
            p.send_invite = !!v.send_invite;
            if (v.password) p.password = v.password;
          }
          return p;
        }}
        columns={[
          {
            key: 'name',
            header: t('Name'),
            sortKey: 'name',
            cell: (r) => (
              <div className="flex items-center gap-3">
                <Thumb src={avatarOf(r)} size="h-8 w-8" rounded="rounded-full" />
                <div className="min-w-0">
                  <span className="block font-medium">
                    {r.name}
                    {me?.id === r.id && <Badge tone="purple" className="ms-1.5">{t('You')}</Badge>}
                  </span>
                  <span className="block truncate text-xs text-slate-500">{r.email}</span>
                </div>
              </div>
            ),
          },
          { key: 'role', header: t('Role'), sortKey: 'role_id', cell: (r) => <Badge tone="blue">{r.role?.name ?? '—'}</Badge> },
          {
            key: 'salary',
            header: t('Per-day pay'),
            cell: (r) => (
              <span className="tabular-nums text-xs text-slate-600 dark:text-slate-300">
                {r.per_day_salary ? `${money(r.per_day_salary)}/day` : '—'}
              </span>
            ),
          },
          {
            key: 'status',
            header: t('Status'),
            sortKey: 'status',
            cell: (r) => (r.status ? <Badge tone="green">{t('Active')}</Badge> : <Badge tone="red">{t('Inactive')}</Badge>),
          },
          {
            key: 'invite',
            header: t('Invite'),
            cell: (r) =>
              me?.id !== r.id && allowed ? (
                <Button
                  size="sm"
                  variant="ghost"
                  icon={<Mail className="h-3.5 w-3.5" />}
                  onClick={(e) => {
                    e.stopPropagation();
                    resendInvite(r);
                  }}
                >
                  {t('Send invite')}
                </Button>
              ) : null,
          },
          { key: 'created_at', header: t('Created at'), sortKey: 'created_at', className: 'whitespace-nowrap text-slate-500' },
        ]}
      />
      <Modal open={!!inviteInfo} onClose={() => setInviteInfo(null)} title={t('Employee Invitation')}>
        {inviteInfo && (
          <div className="space-y-3 text-sm">
            <p className="text-xs text-slate-500">
              {inviteInfo.sent
                ? `Invitation email sent to ${inviteInfo.email}.`
                : 'Email delivery is not configured; share these temporary credentials with the employee:'}
            </p>
            <div className="space-y-1.5 rounded-xl bg-slate-100 p-3 font-mono text-xs dark:bg-slate-800">
              <div>Email: {inviteInfo.email}</div>
              <div>Temp Password: {inviteInfo.password}</div>
            </div>
            <div className="flex justify-end gap-2">
              <Button
                icon={<Copy className="h-4 w-4" />}
                onClick={() => {
                  navigator.clipboard?.writeText(`Email: ${inviteInfo.email}\nPassword: ${inviteInfo.password}`);
                  toast.success(t('Copied'));
                }}
              >
                {t('Copy')}
              </Button>
              <Button variant="primary" onClick={() => setInviteInfo(null)}>
                {t('Done')}
              </Button>
            </div>
          </div>
        )}
      </Modal>
    </>
  );
}
