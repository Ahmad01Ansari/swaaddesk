import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { CalendarCheck, CheckCircle2, Clock, UserCheck, UserX } from 'lucide-react';
import { toast } from 'sonner';
import { api } from '@/lib/api';
import { useConfig, useT } from '@/providers/AppProviders';
import { Badge, Button, Card, Input, PageHeader, Skeleton } from '@/components/ui';

type StaffAttendanceRow = {
  user_id: number;
  name: string;
  email: string;
  role_name: string | null;
  salary_type: 'monthly' | 'daily';
  salary_amount: number;
  working_days_per_month: number;
  per_day_salary: number;
  status: 'present' | 'absent';
  check_in_at: string | null;
  check_out_at: string | null;
  daily_cost: number;
  notes: string | null;
};

type AttendanceResponse = {
  date: string;
  total_labor_cost: number;
  present_count: number;
  staff: StaffAttendanceRow[];
};

export default function Attendance() {
  const t = useT();
  const { money } = useConfig();
  const qc = useQueryClient();
  const [date, setDate] = useState(() => new Date().toISOString().slice(0, 10));

  const query = useQuery({
    queryKey: ['attendance', date],
    queryFn: async () => (await api.get<AttendanceResponse>('admin/attendance', { params: { date } })).data,
  });

  const mark = useMutation({
    mutationFn: async ({ user_id, status }: { user_id: number; status: 'present' | 'absent' }) =>
      (await api.post('admin/attendance/mark', { user_id, date, status })).data,
    onSuccess: () => {
      toast.success(t('Attendance updated.'));
      qc.invalidateQueries({ queryKey: ['attendance'] });
      qc.invalidateQueries({ queryKey: ['attendance', 'me'] });
    },
  });

  const selfCheckIn = useMutation({
    mutationFn: async () => (await api.post('admin/attendance/check-in', {})).data,
    onSuccess: (res) => {
      toast.success(res.message || t('Marked as working today.'));
      qc.invalidateQueries({ queryKey: ['attendance'] });
      qc.invalidateQueries({ queryKey: ['attendance', 'me'] });
    },
  });

  const data = query.data;

  return (
    <div className="space-y-6">
      <PageHeader
        title={t('Staff attendance')}
        description={t('Track who is working today to automatically calculate daily labor costs.')}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Input
              aria-label={t('Date')}
              type="date"
              value={date}
              onChange={(e) => setDate(e.target.value)}
              wrapperClassName="w-40"
            />
            <Button
              variant="primary"
              icon={<CheckCircle2 className="h-4 w-4" />}
              loading={selfCheckIn.isPending}
              onClick={() => selfCheckIn.mutate()}
            >
              {t("I'm working today")}
            </Button>
          </div>
        }
      />

      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
        <Card className="p-4">
          <div className="flex items-center justify-between text-sm text-slate-500">
            <span>{t('Present today')}</span>
            <CalendarCheck className="h-4 w-4 text-emerald-600" />
          </div>
          <p className="mt-2 text-2xl font-bold tabular-nums">
            {data?.present_count ?? 0} <span className="text-sm font-normal text-slate-500">/ {data?.staff.length ?? 0}</span>
          </p>
        </Card>
        <Card className="p-4">
          <div className="flex items-center justify-between text-sm text-slate-500">
            <span>{t('Total daily labor cost')}</span>
            <Clock className="h-4 w-4 text-brand-600" />
          </div>
          <p className="mt-2 text-2xl font-bold tabular-nums text-brand-600 dark:text-brand-400">
            {money(data?.total_labor_cost ?? 0)}
          </p>
        </Card>
      </div>

      <Card className="overflow-hidden">
        {query.isLoading ? (
          <div className="space-y-3 p-4">
            {Array.from({ length: 6 }).map((_, i) => (
              <div key={i} className="flex items-center justify-between gap-4">
                <Skeleton className="h-5 w-40" />
                <Skeleton className="h-5 w-24" />
                <Skeleton className="h-5 w-24" />
                <Skeleton className="h-8 w-28" />
              </div>
            ))}
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead className="border-b border-slate-200 bg-slate-50 text-xs uppercase text-slate-500 dark:border-slate-800 dark:bg-slate-900">
                <tr>
                  <th className="px-4 py-3">{t('Staff')}</th>
                  <th className="px-4 py-3">{t('Role')}</th>
                  <th className="px-4 py-3 text-right">{t('Per-day rate')}</th>
                  <th className="px-4 py-3">{t('Check-in')}</th>
                  <th className="px-4 py-3">{t('Status')}</th>
                  <th className="px-4 py-3 text-right">{t('Mark')}</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
                {(data?.staff ?? []).map((s) => (
                  <tr key={s.user_id} className="hover:bg-slate-50/70 dark:hover:bg-slate-900/40">
                    <td className="px-4 py-3">
                      <p className="font-medium text-slate-900 dark:text-white">{s.name}</p>
                      <p className="text-xs text-slate-500">{s.email}</p>
                    </td>
                    <td className="px-4 py-3">
                      <Badge tone="blue">{s.role_name ?? 'Staff'}</Badge>
                    </td>
                    <td className="px-4 py-3 text-right tabular-nums">
                      {s.per_day_salary > 0 ? money(s.per_day_salary) : <span className="text-slate-400">—</span>}
                    </td>
                    <td className="px-4 py-3 text-xs text-slate-500">
                      {s.check_in_at ?? '—'}
                    </td>
                    <td className="px-4 py-3">
                      {s.status === 'present' ? (
                        <Badge tone="green">{t('Present')}</Badge>
                      ) : (
                        <Badge tone="gray">{t('Absent')}</Badge>
                      )}
                    </td>
                    <td className="px-4 py-3 text-right">
                      <div className="inline-flex gap-1.5">
                        <Button
                          size="sm"
                          variant={s.status === 'present' ? 'primary' : 'secondary'}
                          icon={<UserCheck className="h-3.5 w-3.5" />}
                          loading={mark.isPending && mark.variables?.user_id === s.user_id && mark.variables?.status === 'present'}
                          onClick={() => mark.mutate({ user_id: s.user_id, status: 'present' })}
                        >
                          {t('Present')}
                        </Button>
                        <Button
                          size="sm"
                          variant={s.status === 'absent' ? 'danger' : 'ghost'}
                          icon={<UserX className="h-3.5 w-3.5" />}
                          loading={mark.isPending && mark.variables?.user_id === s.user_id && mark.variables?.status === 'absent'}
                          onClick={() => mark.mutate({ user_id: s.user_id, status: 'absent' })}
                        >
                          {t('Absent')}
                        </Button>
                      </div>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </div>
  );
}
