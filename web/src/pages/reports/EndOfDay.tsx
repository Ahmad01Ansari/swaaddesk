import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { AlertTriangle, CheckCircle2, Lock, Mail, PlayCircle, TrendingUp, Wallet } from 'lucide-react';
import { toast } from 'sonner';
import { api } from '@/lib/api';
import { useConfig, useT } from '@/providers/AppProviders';
import { Badge, Button, Card, Input, PageHeader, PageSkeleton } from '@/components/ui';

type BusinessDayData = {
  date: string;
  status: 'not_opened' | 'open' | 'closed';
  business_day: {
    uuid: string;
    opened_at: string | null;
    closed_at: string | null;
    opening_cash: number;
    counted_closing_cash: number | null;
    expected_closing_cash: number | null;
    cash_variance: number | null;
    notes: string | null;
    report_emailed_at: string | null;
  } | null;
  metrics: {
    order_count: number;
    in_progress_orders: number;
    open_registers_count: number;
    opening_cash: number;
    expected_closing_cash: number;
    total_sales: number;
    cash_sales: number;
    digital_sales: number;
    room_charge_sales: number;
    tax_amount: number;
    discount_amount: number;
    dine_in_sales: number;
    pickup_sales: number;
    delivery_sales: number;
    room_order_sales: number;
    ingredient_cost: number;
    expense_cost: number;
    labor_cost: number;
    present_staff_count: number;
    total_cost: number;
    net_profit: number;
    food_cost_pct: number;
    labor_cost_pct: number;
  };
  goals: {
    daily_sales_goal: number;
    daily_profit_goal: number;
    food_cost_limit_pct: number;
    labor_cost_limit_pct: number;
    eod_report_email: string | null;
  };
};

type HistoryRow = {
  uuid: string;
  business_date: string;
  status: string;
  opening_cash: number;
  counted_closing_cash: number | null;
  expected_closing_cash: number | null;
  cash_variance: number | null;
  total_sales: number;
  ingredient_cost: number;
  expense_cost: number;
  labor_cost: number;
  net_profit: number;
  closed_at: string | null;
  report_emailed_at: string | null;
};

export default function EndOfDay() {
  const t = useT();
  const { money } = useConfig();
  const qc = useQueryClient();
  const [openingCash, setOpeningCash] = useState('0');
  const [countedCash, setCountedCash] = useState('');
  const [notes, setNotes] = useState('');

  const current = useQuery({
    queryKey: ['business-day', 'current'],
    queryFn: async () => (await api.get<BusinessDayData>('admin/business-day/current')).data,
  });

  const history = useQuery({
    queryKey: ['business-day', 'history'],
    queryFn: async () => (await api.get<{ items: HistoryRow[] }>('admin/business-day/history')).data,
  });

  const openDay = useMutation({
    mutationFn: async () => (await api.post('admin/business-day/open', { opening_cash: Number(openingCash) || 0 })).data,
    onSuccess: (res) => {
      toast.success(res.message || t('Business day opened.'));
      qc.invalidateQueries({ queryKey: ['business-day'] });
    },
  });

  const closeDay = useMutation({
    mutationFn: async () =>
      (
        await api.post('admin/business-day/close', {
          ...(countedCash.trim() !== '' ? { counted_closing_cash: Number(countedCash) } : {}),
          ...(notes.trim() !== '' ? { notes: notes.trim() } : {}),
        })
      ).data,
    onSuccess: (res) => {
      toast.success(res.message || t('Business day closed.'));
      qc.invalidateQueries({ queryKey: ['business-day'] });
      qc.invalidateQueries({ queryKey: ['pos', 'cashbook'] });
    },
  });

  if (current.isLoading) {
    return <PageSkeleton />;
  }

  const d = current.data;
  if (!d) return null;
  const { metrics: m, goals: g } = d;
  const foodOver = m.food_cost_pct > g.food_cost_limit_pct && m.total_sales > 0;
  const laborOver = m.labor_cost_pct > g.labor_cost_limit_pct && m.total_sales > 0;
  const liveCounted =
    d.status === 'closed'
      ? d.business_day?.counted_closing_cash ?? null
      : countedCash.trim() !== '' && !Number.isNaN(Number(countedCash))
        ? Number(countedCash)
        : null;
  const liveVariance =
    d.status === 'closed'
      ? d.business_day?.cash_variance ?? null
      : liveCounted !== null
        ? liveCounted - m.expected_closing_cash
        : null;
  const liveNetProfit = liveVariance !== null ? m.net_profit + liveVariance : m.net_profit;
  const salesPct = g.daily_sales_goal > 0 ? Math.min(100, Math.round((m.total_sales / g.daily_sales_goal) * 100)) : null;
  const profitPct = g.daily_profit_goal > 0 ? Math.min(100, Math.round((liveNetProfit / g.daily_profit_goal) * 100)) : null;

  return (
    <div className="space-y-6">
      <PageHeader
        title={t('End of day & Z-Report')}
        description={t('Review daily sales, ingredient & labor costs, reconcile cash, and email the closing report to Admin.')}
        actions={
          <div className="flex items-center gap-2">
            {d.status === 'closed' ? (
              <Badge tone="green">
                <CheckCircle2 className="h-3.5 w-3.5" /> {t('Closed for')} {d.date}
              </Badge>
            ) : d.status === 'open' ? (
              <Badge tone="blue">{t('Open')}: {d.date}</Badge>
            ) : (
              <Badge tone="amber">{t('Not opened yet')}: {d.date}</Badge>
            )}
          </div>
        }
      />

      {d.status !== 'closed' && (
        <Card className="flex flex-col gap-4 p-4 sm:flex-row sm:items-end sm:justify-between">
          <div>
            <h2 className="text-sm font-semibold text-slate-900 dark:text-white">{t('Start / Opening cash float')}</h2>
            <p className="text-xs text-slate-500">
              {t('Leave at 0 if you operate without a cash till, or enter today’s starting cash float.')}
            </p>
          </div>
          <div className="flex flex-wrap items-end gap-2">
            <Input
              label={t('Opening cash')}
              type="number"
              step="0.01"
              value={openingCash}
              onChange={(e) => setOpeningCash(e.target.value)}
              wrapperClassName="w-36"
            />
            <Button variant="secondary" icon={<PlayCircle className="h-4 w-4" />} loading={openDay.isPending} onClick={() => openDay.mutate()}>
              {d.status === 'open' ? t('Update opening cash') : t('Open business day')}
            </Button>
          </div>
        </Card>
      )}

      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <Card className="p-4">
          <p className="text-xs font-medium text-slate-500">{t('Total sales')} ({m.order_count} {t('orders')})</p>
          <p className="mt-1 text-2xl font-bold tabular-nums">{money(m.total_sales)}</p>
          {salesPct !== null && (
            <p className="mt-1 text-xs text-slate-500">
              {salesPct}% {t('of')} {money(g.daily_sales_goal)} {t('goal')}
            </p>
          )}
        </Card>
        <Card className="p-4">
          <p className="text-xs font-medium text-slate-500">{t('Ingredient / COGS cost')}</p>
          <p className="mt-1 text-2xl font-bold tabular-nums">{money(m.ingredient_cost)}</p>
          <div className="mt-1 flex items-center gap-1.5 text-xs">
            <Badge tone={foodOver ? 'red' : 'green'}>
              {m.food_cost_pct}% / {g.food_cost_limit_pct}% {t('limit')}
            </Badge>
          </div>
        </Card>
        <Card className="p-4">
          <p className="text-xs font-medium text-slate-500">
            {t('Labor + Expenses')} ({m.present_staff_count} {t('staff')})
          </p>
          <p className="mt-1 text-2xl font-bold tabular-nums">{money(m.labor_cost + m.expense_cost)}</p>
          <div className="mt-1 flex items-center gap-1.5 text-xs">
            <Badge tone={laborOver ? 'red' : 'green'}>
              {t('Labor')} {m.labor_cost_pct}% / {g.labor_cost_limit_pct}% {t('limit')}
            </Badge>
          </div>
        </Card>
        <Card className="p-4">
          <div className="flex items-center justify-between text-xs font-medium text-slate-500">
            <span>{t('Net profit')}</span>
            <TrendingUp className="h-4 w-4 text-emerald-600" />
          </div>
          <p className={`mt-1 text-2xl font-bold tabular-nums ${liveNetProfit < 0 ? 'text-red-600' : 'text-emerald-600'}`}>
            {money(liveNetProfit)}
          </p>
          {profitPct !== null && (
            <p className="mt-1 text-xs text-slate-500">
              {profitPct}% {t('of')} {money(g.daily_profit_goal)} {t('goal')}
            </p>
          )}
          {liveVariance !== null && Math.abs(liveVariance) >= 0.01 && (
            <p className="mt-1 text-xs text-slate-500">
              {t('Includes')} {liveVariance > 0 ? `+${money(liveVariance)}` : money(liveVariance)} {t('cash variance')}
            </p>
          )}
        </Card>
      </div>

      <div className="grid gap-4 lg:grid-cols-2">
        <Card className="p-5 space-y-3">
          <h3 className="text-sm font-semibold text-slate-900 dark:text-white">{t('Revenue & tender breakdown')}</h3>
          <dl className="space-y-2 text-sm">
            <div className="flex justify-between"><dt className="text-slate-500">{t('Cash sales')}</dt><dd className="tabular-nums font-medium">{money(m.cash_sales)}</dd></div>
            <div className="flex justify-between"><dt className="text-slate-500">{t('UPI / Card / Digital sales')}</dt><dd className="tabular-nums font-medium">{money(m.digital_sales)}</dd></div>
            <div className="flex justify-between"><dt className="text-slate-500">{t('Hotel room charges (folio)')}</dt><dd className="tabular-nums font-medium">{money(m.room_charge_sales)}</dd></div>
            <div className="flex justify-between border-t border-slate-200 pt-2 dark:border-slate-800">
              <dt className="text-slate-500">{t('Dine-in / Takeaway / Delivery / Room')}</dt>
              <dd className="tabular-nums text-xs text-slate-500">
                {money(m.dine_in_sales)} · {money(m.pickup_sales)} · {money(m.delivery_sales)} · {money(m.room_order_sales)}
              </dd>
            </div>
          </dl>
        </Card>

        <Card className="p-5 space-y-3">
          <div className="flex items-center justify-between">
            <h3 className="text-sm font-semibold text-slate-900 dark:text-white">{t('Cash drawer reconciliation')}</h3>
            <Wallet className="h-4 w-4 text-slate-400" />
          </div>
          <dl className="space-y-2 text-sm">
            <div className="flex justify-between"><dt className="text-slate-500">{t('Opening cash')}</dt><dd className="tabular-nums">{money(m.opening_cash)}</dd></div>
            <div className="flex justify-between"><dt className="text-slate-500">+ {t('Cash sales')}</dt><dd className="tabular-nums">{money(m.cash_sales)}</dd></div>
            <div className="flex justify-between"><dt className="text-slate-500">- {t('Operating expenses')}</dt><dd className="tabular-nums">{money(m.expense_cost)}</dd></div>
            <div className="flex justify-between border-t border-slate-200 pt-2 font-semibold dark:border-slate-800">
              <dt>{t('Expected closing cash')}</dt>
              <dd className="tabular-nums">{money(m.expected_closing_cash)}</dd>
            </div>
            {liveCounted !== null && (
              <div className="flex justify-between">
                <dt className="text-slate-500">{t('Cash remaining in drawer')}</dt>
                <dd className="tabular-nums font-semibold text-brand-600 dark:text-brand-400">{money(liveCounted)}</dd>
              </div>
            )}
            {liveVariance !== null && (
              <div className="flex items-center justify-between">
                <dt className="text-slate-500">{t('Difference (Over / Short)')}</dt>
                <dd>
                  <Badge tone={Math.abs(liveVariance) < 0.01 ? 'green' : liveVariance > 0 ? 'blue' : 'red'}>
                    {liveVariance > 0 ? `+${money(liveVariance)}` : money(liveVariance)}
                  </Badge>
                </dd>
              </div>
            )}
          </dl>
        </Card>
      </div>

      {d.status !== 'closed' ? (
        <Card className="p-5 space-y-4 border-brand-200 dark:border-brand-900">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-base font-semibold text-slate-900 dark:text-white">{t('Close for today & email Z-Report')}</h3>
              <p className="text-xs text-slate-500">
                {t('Closes any open registers, locks today’s summary, and emails the full report to')}{' '}
                <strong>{g.eod_report_email || t('Organization Admin')}</strong>.
              </p>
            </div>
            {m.in_progress_orders > 0 && (
              <Badge tone="red">
                <AlertTriangle className="h-3.5 w-3.5" /> {m.in_progress_orders} {t('orders still in progress')}
              </Badge>
            )}
          </div>
          <div className="grid gap-3 sm:grid-cols-2">
            <Input
              label={t('Cash remaining in drawer')}
              type="number"
              step="0.01"
              placeholder={String(m.expected_closing_cash)}
              help={t('Enter the physical cash in the drawer to update closing cash & variance live')}
              value={countedCash}
              onChange={(e) => setCountedCash(e.target.value)}
            />
            <Input
              label={t('Closing notes (optional)')}
              placeholder={t('Shift handover or variance remarks')}
              value={notes}
              onChange={(e) => setNotes(e.target.value)}
            />
          </div>
          {countedCash.trim() !== '' && (
            <p className="text-sm text-slate-600 dark:text-slate-300">
              {t('Cash variance (Over / Short)')}:{' '}
              <strong className="tabular-nums">{money(Number(countedCash) - m.expected_closing_cash)}</strong>
            </p>
          )}
          <Button
            variant="primary"
            size="lg"
            icon={<Lock className="h-4 w-4" />}
            disabled={m.in_progress_orders > 0}
            loading={closeDay.isPending}
            onClick={() => closeDay.mutate()}
          >
            {t('Close Business Day & Email Report')}
          </Button>
        </Card>
      ) : (
        <Card className="p-5 flex items-center justify-between bg-emerald-50/70 dark:bg-emerald-950/30 border-emerald-200 dark:border-emerald-900">
          <div className="flex items-center gap-3">
            <Mail className="h-5 w-5 text-emerald-600" />
            <div>
              <p className="text-sm font-semibold text-emerald-900 dark:text-emerald-200">
                {t('Today’s business day is closed')}
              </p>
              <p className="text-xs text-emerald-700 dark:text-emerald-300">
                {d.business_day?.report_emailed_at
                  ? `${t('Z-Report emailed at')} ${d.business_day.report_emailed_at}`
                  : t('Snapshot saved in history.')}
              </p>
            </div>
          </div>
        </Card>
      )}

      <Card className="overflow-hidden">
        <div className="border-b border-slate-200 px-4 py-3 dark:border-slate-800">
          <h3 className="text-sm font-semibold text-slate-900 dark:text-white">{t('Recent closed business days')}</h3>
        </div>
        <div className="overflow-x-auto">
          <table className="w-full text-left text-sm">
            <thead className="bg-slate-50 text-xs uppercase text-slate-500 dark:bg-slate-900">
              <tr>
                <th className="px-4 py-2.5">{t('Date')}</th>
                <th className="px-4 py-2.5 text-right">{t('Sales')}</th>
                <th className="px-4 py-2.5 text-right">{t('Ingredients')}</th>
                <th className="px-4 py-2.5 text-right">{t('Expenses')}</th>
                <th className="px-4 py-2.5 text-right">{t('Labor')}</th>
                <th className="px-4 py-2.5 text-right">{t('Net profit')}</th>
                <th className="px-4 py-2.5 text-right">{t('Cash variance')}</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-100 dark:divide-slate-800">
              {(history.data?.items ?? []).length === 0 ? (
                <tr>
                  <td colSpan={7} className="px-4 py-6 text-center text-slate-400">
                    {t('No closed business days yet.')}
                  </td>
                </tr>
              ) : (
                (history.data?.items ?? []).map((h) => (
                  <tr key={h.uuid}>
                    <td className="px-4 py-2.5 font-medium">{h.business_date}</td>
                    <td className="px-4 py-2.5 text-right tabular-nums">{money(h.total_sales)}</td>
                    <td className="px-4 py-2.5 text-right tabular-nums">{money(h.ingredient_cost)}</td>
                    <td className="px-4 py-2.5 text-right tabular-nums">{money(h.expense_cost)}</td>
                    <td className="px-4 py-2.5 text-right tabular-nums">{money(h.labor_cost)}</td>
                    <td className="px-4 py-2.5 text-right tabular-nums font-semibold">{money(h.net_profit)}</td>
                    <td className="px-4 py-2.5 text-right tabular-nums">
                      {h.cash_variance !== null ? money(h.cash_variance) : '—'}
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      </Card>
    </div>
  );
}
