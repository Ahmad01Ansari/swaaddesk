# Restaurant POS — Complete Developer, Admin & User Walkthrough

Welcome to **Restaurant POS**. This document is your complete, self-paced guide to understanding the system from **both sides**:
1. **Developer Side:** How the codebase is structured, how the Rust backend and React frontend communicate, how the database auto-bootstraps, and how to develop/test/extend it.
2. **Admin & User Side (Hands-On Manual):** A step-by-step walkthrough where you will configure an organization profile, add sample menu/table data, take an order on the POS, process it in the Kitchen Display, test the guest QR Digital Menu, and verify reports—confirming the purpose of every page along the way.

---

## Quick Reference: Your Local Running Setup

| Component | Details |
| :--- | :--- |
| **App URL** | `http://localhost:8090` |
| **Admin Login** | `admin@example.com` / `admin123` |
| **Database** | MariaDB 11.8.6 on `127.0.0.1:3307` (db: `pos`, user: `pos`, pass: `pos`) |
| **Backend Binary** | `server/target/debug/pos-server` (Rust + Axum) |
| **Frontend Build** | `web/dist` (React 18 + Vite + Tailwind CSS v4) |
| **Persistent Data** | `data/` (`uploads/`, `backups/`, `lang/`, `tmp/`) |

---

# Part 1: Developer Guide (How It Is Built)

## 1.1 High-Level Architecture

Restaurant POS is a **single-binary monolith** paired with a **Single Page Application (SPA)**:

```text
Browser (POS / Kitchen Display / Digital Menu / Admin)
   │
   ▼ HTTP / HTTPS
pos-server (Rust + Axum)
   ├── /             ──► Serves React SPA (web/dist/index.html + hashed assets)
   ├── /storage/*    ──► Serves uploaded images (DATA_DIR/uploads)
   └── /api/v1/*     ──► 35+ modular JSON API routers
                            │
                            ├──► MariaDB / MySQL (via sqlx)
                            ├──► DATA_DIR (uploads, backups, lang, tmp)
                            └──► Mail (SMTP/Mailgun), SMS (Twilio/Vonage), WhatsApp
```

- **No separate web server needed in production:** `pos-server` serves both the API and the compiled frontend (`web/dist`), falling back to `index.html` for client-side React Router paths.
- **No separate migration CLI needed at boot:** On startup, `pos-server` connects to MariaDB, acquires an advisory lock (`pos_app_schema`), creates tables if the DB is empty, applies any pending migrations, seeds default roles/payment methods/admin user, and loads settings into memory.

---

## 1.2 Backend (`server/`) Codebase Map

| Path | Responsibility |
| :--- | :--- |
| `server/src/main.rs` | CLI entrypoint (`serve`, `migrate`, `set-password`, `healthcheck`), Axum router wiring, Tower middleware (compression, timeouts, panic catching, tracing). |
| `server/src/config.rs` | Reads deployment env vars (`PORT`, `DATABASE_URL` / `DB_*`, `DATA_DIR`, `WEB_DIR`, `ADMIN_*`, `TRUSTED_PROXIES`, `DEMO_MODE`, `THROTTLE_MAX_ATTEMPTS`). |
| `server/src/state.rs` | Shared `AppState` (DB pool, in-memory `SettingsStore`, `Lang` i18n store, HTTP client, rate limiter). |
| `server/src/bootstrap.rs` | Auto-creates schema from `sql/schema.sql`, runs incremental `MIGRATIONS`, adds performance indexes, and seeds initial `Admin` / `Order taker` / `Chef` / `Biller` / `Manager` roles + `Cash` / `Card` payment methods + admin user. |
| `server/src/auth.rs` | `bcrypt` password hashing, `SHA-256` API token hashing, permission checks (`can(...)`), and session/token extraction. |
| `server/src/middleware.rs` | Rate limiting, security headers (CSP, `nosniff`, frame-ancestors), demo mode guard, request context. |
| `server/src/settings.rs` | Loads & caches all restaurant-level settings from the DB `settings` table (tax, currency, mail, SMS, WhatsApp, digital menu, etc.). |
| `server/src/api/mod.rs` | Merges all 35+ API sub-routers under `/api/v1`. |
| `server/src/api/*.rs` | Feature-specific handlers: `pos.rs`, `sales.rs`, `digital_menu.rs`, `email_otp.rs`, `food_items.rs`, `food_categories.rs`, `modifiers.rs`, `ingredients.rs`, `service_tables.rs`, `seating.rs`, `cashbooks.rs`, `reports.rs`, `dashboard.rs`, `rooms.rs`, `backups.rs`, `settings.rs`, `users.rs`, `roles.rs`, `print.rs`, `import_export.rs`, etc. |
| `server/sql/schema.sql` | Full MariaDB/MySQL schema for fresh installations. |
| `server/lang/en.json` | Source English strings collected from both Rust (`tr!()` macro) and React (`t()`). |

---

## 1.3 Frontend (`web/`) Codebase Map

| Path | Responsibility |
| :--- | :--- |
| `web/src/main.tsx` | App bootstrap, mounts React root with providers and router. |
| `web/src/routes.tsx` | All client-side routes wrapped with `RequireAuth`, `GuestOnly`, and `Gate` (permission + mode checks matching the backend). |
| `web/src/nav.tsx` | Sidebar navigation groups (`Main`, `Rooms`, `Catalog`, `Expenses`, `People`, `Reports`, `Setup`, `Me`) and `settingsTabs` (13 tabs). |
| `web/src/providers/` | `AppProviders` providing `useAuth()`, `useConfig()`, `useT()` (translations), theme (light/dark), and TanStack `QueryClient`. |
| `web/src/layout/AppShell.tsx` | Main admin layout (collapsible sidebar, top bar, `Ctrl+K` Command Palette, theme switcher, user menu). |
| `web/src/components/` | Reusable UI primitives (`Modal`, `Button`, `Badge`, `Spinner`), `CrudPage` (generic CRUD table/modal builder), `pos/` (cart, seating dialog), `catalog/`, `reports/`. |
| `web/src/pages/` | Feature screens organized by domain (`pos/`, `kitchen/`, `digital-menu/`, `dashboard/`, `sales/`, `catalog/`, `setup/`, `settings/`, `reports/`, `rooms/`, `people/`, `expenses/`, `cashbooks/`, `system/`, `print/`, `auth/`). |
| `web/vite.config.ts` | Vite config with `@/` alias, manual vendor/chart chunk splitting, `/api` + `/storage` dev proxy, and matching CSP headers for `vite preview`. |

---

## 1.4 Developer Workflow & Commands

### Running in Development Mode (Hot Reload)
If you want to edit React code with instant hot reload:
1. Keep MariaDB running on `3307` and `pos-server` running on `8090` (note: `web/vite.config.ts` proxies `/api` and `/storage` to `127.0.0.1:9107` by default—update `proxy` target in `web/vite.config.ts` to `8090` if you use `npm run dev` against port `8090`).
2. Run `cd web && npm run dev` and open Vite's dev URL (`http://localhost:5173`).

### Building & Verifying Changes
- **Rebuild frontend + extract translation keys:** `cd web && npm run build`
- **Typecheck & frontend unit tests:** `cd web && npm run typecheck && npm test`
- **Backend tests & linter:** `cd server && ~/.cargo/bin/cargo test && ~/.cargo/bin/cargo clippy --all-targets`
- **Reset a forgotten user password:** `./server/target/debug/pos-server set-password admin@example.com newpass`

---

# Part 2: Step-by-Step Hands-On Walkthrough (Admin & User Side)

Follow these steps **one by one** in your browser at `http://localhost:8090`. Each step tells you **which page to open**, **what sample data to enter**, and **what to confirm** before moving to the next step.

---

## Step 0: Sign In & Explore the Dashboard
- **URL:** `http://localhost:8090/auth/login` → redirects to `/admin/dashboard`
- **What to do:**
  1. Sign in with `admin@example.com` and `admin123`.
  2. Look at the **Dashboard** (`/admin/dashboard`):
     - Top bar: Sidebar toggle, **`Search Ctrl K`** (command palette to jump to any page), **Light/Dark mode** toggle, and Account avatar.
     - Timeframe tabs: **Today**, **This month**, **This year**, and **Refresh**.
     - KPI cards: `Sales amount`, `Profit`, `Total Expenses`, `Profit after expenses`.
     - Charts & widgets: `Sales by month`, `Revenue breakdown`, `Last sold items`, and `Shortcuts`.
- **Confirm:** Everything is `0.00$` right now because we haven't created any orders yet. By the end of this walkthrough, you'll see real numbers here.

---

## Step 1: Set Up Your Organization Profile (Settings)
- **URL:** Sidebar → **Setup → Settings** (`/admin/settings/general`)
- **Purpose:** Configure your restaurant's identity, tax rules, currency, and receipt layout.
- **What to do (Sample Organization Profile):**
  1. **General tab:**
     - **App / Restaurant Name:** `The Hungry Penguin Bistro`
     - **Phone:** `+1 555 019 2834`
     - **Email:** `hello@hungrypenguin.local`
     - **Address:** `42 Harbor Street, Suite 100`
     - Save changes.
  2. **Currency tab (`/admin/settings/currency`):**
     - Verify your currency symbol (e.g., `$` or your local currency) and symbol placement.
  3. **Tax tab (`/admin/settings/tax`):**
     - Set a default tax rate (for example, `10%`, inclusive or exclusive) and save.
  4. **Appearance tab (`/admin/settings/appearance`):**
     - Optionally upload a restaurant logo or sign-in background.
  5. **Invoice printing tab (`/admin/settings/invoice-printing`):**
     - Inspect thermal/A4 paper size, header/footer text, and whether to show the logo on printed bills.
  6. **Advance tab (`/admin/settings/advance`):**
     - Notice the **mode toggles** here (e.g., Cashbooks, Room Reservations, Expiry Date, Digital Menu Ordering rules: *Require a table code*, *Require a verified email address*, *Table code valid for (hours)*).
     - *Tip for local testing:* Since we haven't configured an SMTP server locally, keep **Require a verified email address** off (or note it is paused until Outgoing mail is configured), and leave **Require a table code** on so you can test the 6-digit table code flow in Step 8!
- **Confirm:** Refresh the page—your restaurant name appears in the app branding/settings, and all 13 settings tabs are clear.

---

## Step 2: Set Up Service Tables, Payment Methods & Pickup Points
- **Purpose:** Define where guests sit, how they pay, and where takeaway orders are collected.
- **What to do:**
  1. Go to **Setup → Service tables** (`/admin/service-tables`).
     - Click **Add** and create 3 sample tables:
       - `Table 1`
       - `Table 2`
       - `Patio 1`
     - Notice each table row has actions for **QR code** (opens a printable QR modal + direct link to `/dm?...`) and **Open table** (generates a 6-digit table code for guest digital-menu ordering).
  2. Go to **Setup → Payment methods** (`/admin/payment-methods`).
     - Verify `Cash` and `Card` are already seeded. Optionally add `UPI` or `Gift Card`.
  3. Go to **Setup → Pickup points** (`/admin/pickup-points`).
     - Add a pickup counter such as `Front Counter` or `Drive-Up Window` (used for Pickup orders in POS).
- **Confirm:** You now have tables, payment methods, and a pickup point ready for orders.

---

## Step 3: Build Your Menu Catalog (Sample Data)
Follow the catalog order—**Categories → Ingredients → Modifiers → Food items**—so everything links cleanly.

1. **Food categories (`/admin/categories`):**
   - Create 3 categories:
     - `Burgers`
     - `Drinks`
     - `Desserts`
2. **Ingredients (`/admin/ingredients`):**
   - Add a couple of tracked ingredients (e.g., `Beef Patty`, `Brioche Bun`, `Cola Syrup`) with stock quantities and low-stock alert thresholds so you can see how stock deduction and **Reports → Stock alerts** work.
3. **Modifiers (`/admin/modifiers`):**
   - Add optional add-ons that guests/cashiers can attach to items:
     - `Extra Cheese` (e.g., price `1.50`)
     - `Crispy Bacon` (e.g., price `2.00`)
     - `No Ice` (price `0.00`)
4. **Food items (`/admin/products` → click Add → `/admin/products/new`):**
   - Create 3 sample menu items:
     - **Classic Penguin Burger** — Category: `Burgers`, Price: `12.00`, Cost: `4.50`, Destination: **Kitchen**, attach Modifiers (`Extra Cheese`, `Crispy Bacon`) and Ingredients (`Beef Patty`, `Brioche Bun`).
     - **Iced Craft Cola** — Category: `Drinks`, Price: `3.50`, Cost: `0.80`, Destination: **Bar**, attach Modifier (`No Ice`).
     - **Warm Chocolate Brownie** — Category: `Desserts`, Price: `6.00`, Cost: `1.75`, Destination: **Kitchen**.
- **Confirm:** Open **Catalog → Food items** (`/admin/products`) and verify all 3 items appear with their categories, prices, and Kitchen/Bar routing.

---

## Step 4: Inspect Staff Roles & Users (RBAC)
- **URL:** **People → User roles** (`/admin/user-roles`) and **People → Users** (`/admin/users`)
- **Purpose:** Understand how staff access is separated.
- **What to do:**
  1. Open **User roles** and inspect the 5 pre-seeded roles: `Admin`, `Order taker`, `Chef`, `Biller`, `Manager`.
  2. Click edit on `Chef` or `Order taker` to see the granular permission checkboxes (e.g., `Chef` only gets `kitchen_portal`, `Order taker` gets `pos_portal`, etc.).
  3. Optionally create a test staff user (e.g., `chef@hungrypenguin.local` with role `Chef`) or a sample customer in **People → Customers** (`/admin/customers`).
- **Confirm:** You understand how different staff logins automatically land on their allowed work surface (POS vs Kitchen Display vs Admin).

---

## Step 5: Open a Cash Register Shift
- **URL:** **Main → Cash books** (`/admin/cashbooks`)
- **Purpose:** Track opening cash, cash sales, expenses, and closing drawer balance per shift.
- **What to do:**
  1. Open **Cash books** and start/open a cash register shift with an opening amount (e.g., `100.00`).
- **Confirm:** An open cash book shift is active for your POS session.

---

## Step 6: Take Your First Order on the Point of Sale (POS)
- **URL:** **Main → Point of sale** (`/admin/pos`)
- **Purpose:** Full-screen counter/waiter order-taking terminal.
- **What to do:**
  1. Notice the layout: **Category rail** + **Search / Barcode** + **Product grid** on one side, and the **Order Cart** on the other.
  2. Select **Dine-in** and pick `Table 1`.
  3. Tap **Classic Penguin Burger** → choose modifier `Extra Cheese` and add a chef note (e.g., `"Medium well"`).
  4. Tap **Iced Craft Cola** (goes to Bar) and **Warm Chocolate Brownie**.
  5. Test adding a **Discount** or **Tip**, then **Submit / Send to Kitchen** (or complete payment with `Cash` / `Card`).
- **Confirm:** The order is created, assigned a receipt/order number, and sent to the Kitchen Display.

---

## Step 7: Process the Order in the Kitchen Display (KDS)
- **URL:** **Main → Kitchen display** (`/admin/kitchen-display`)
- **Purpose:** Live wall-screen board for chefs and bartenders.
- **What to do:**
  1. Open **Kitchen display** (you can open it in a second browser tab side-by-side with POS!).
  2. Notice the **Kitchen** and **Bar** queues, the color-coded elapsed timer (`<10m` green, `10–20m` amber, `>20m` red), and the full-screen toggle.
  3. Acknowledge the new order, tick off individual items (e.g., `Classic Penguin Burger`, `Warm Chocolate Brownie`), or mark the entire order **Ready**.
- **Confirm:** The order updates in real time and clears from the active prep queue once completed.

---

## Step 8: Test the Guest QR Digital Menu
- **URL:** Public route `/dm` (get the exact table link from **Setup → Service tables** → **QR code** button)
- **Purpose:** Let dine-in guests scan a table QR code on their phone and order directly to the kitchen.
- **What to do:**
  1. In **Setup → Service tables**, click **Open table** on `Table 2` to generate its 6-digit table code.
  2. Click the **QR code** icon on `Table 2` and open its link in a new tab (or incognito window).
  3. Browse your `Burgers`, `Drinks`, and `Desserts`, add an item with modifiers to the bag, enter the 6-digit table code, and place the order.
  4. Switch back to **Kitchen display** (`/admin/kitchen-display`) and **Point of sale** (`/admin/pos`) to see the guest's order arrive immediately!
- **Confirm:** Guest orders are priced server-side and flow straight into POS + KDS.

---

## Step 9: Review Sales, Receipts, Reports & Backups
Now that you have real completed orders, check the back-office screens:
1. **Main → Sales** (`/admin/sales`): View your completed orders, open a sale (`/admin/sales/:uuid/view`), or open the printable receipt (`/print/sale/:uuid`).
2. **Main → Dashboard** (`/admin/dashboard`): Click **Refresh**—your `Sales amount`, `Profit`, `Tax`, `Sales by month`, `Revenue breakdown`, and `Last sold items` now reflect your test orders!
3. **Reports:** Explore **Sales report** (`/admin/overall-sale-report`), **Category report** (`/admin/category-based-report`), **Most sold items** (`/admin/most-sold-items-report`), **Tax report** (`/admin/tax-report`), and **Stock alerts** (`/admin/stock-alerts`)—all support filtering, CSV export, and printing.
4. **Setup → Activity logs** (`/admin/activity-logs`): See the audit trail of actions you just performed.
5. **Setup → Database backups** (`/admin/backup`): Create a manual backup snapshot and see how one-click download/restore works.

---

## Step 10: Optional Modules (Rooms, Expenses & Languages)
- **Expenses (`/admin/expenses`, `/admin/expense-types`):** Create an expense type (e.g., `Produce`) and log an expense against your open Cash book.
- **Languages (`/admin/languages`):** Inspect `en.json` and see how translations can be edited or new RTL/LTR languages added from the UI.
- **Rooms & Reservations (`/admin/reservations`, `/admin/guest-rooms`):** Enabled when `room_reservations_enabled` is toggled on in **Settings → Advance**—lets hotels bill restaurant orders directly to a guest's room stay.

---

# Part 3: Page-by-Page Purpose Matrix

| Route | Menu Section | Who Uses It | Purpose |
| :--- | :--- | :--- | :--- |
| `/auth/login`, `/register`, `/recover` | Public | All Staff | Sign in, optional self-registration, password reset |
| `/dm` | Public | Guests | QR-based mobile digital menu & self-ordering |
| `/admin/dashboard` | Main | Admin / Manager | KPIs, monthly sales comparison, revenue breakdown |
| `/admin/pos` | Main | Cashier / Waiter | Full-screen order taking, cart, modifiers, split/pay |
| `/admin/kitchen-display` | Main | Chef / Bar | Live Kitchen & Bar ticket board with prep timers |
| `/admin/sales` | Main | Cashier / Manager | Order history, invoice details, refunds/cancellations |
| `/admin/cashbooks` | Main | Cashier / Manager | Shift-based cash drawer open/close & cash book |
| `/admin/products`, `/categories`, `/modifiers`, `/ingredients` | Catalog | Admin / Manager | Menu items, categories, add-ons, and stock ingredients |
| `/admin/expenses`, `/expense-types` | Expenses | Admin / Manager | Operating expense tracking tied to cash books |
| `/admin/customers`, `/users`, `/user-roles` | People | Admin / Manager | Customer directory, staff accounts, RBAC permissions |
| `/admin/overall-sale-report` (+ 7 other reports) | Reports | Admin / Manager | Sales, category, top items, tax, expense, stock & expiry reports |
| `/admin/service-tables`, `/payment-methods`, `/pickup-points` | Setup | Admin | Dining tables + QR codes, payment types, pickup counters |
| `/admin/imports-exports`, `/languages`, `/backup`, `/activity-logs` | Setup | Admin | Bulk CSV/Excel, i18n editor, DB backups, audit logs |
| `/admin/settings/:tab` | Setup | Admin | 13 configuration tabs (org profile, tax, currency, mail, SMS, etc.) |
| `/admin/reservations`, `/guest-rooms` | Rooms | Hotel Front Desk | Room inventory, bookings, and room-service billing |
| `/admin/account`, `/my-logs` | Me | All Staff | Personal profile, password change, personal activity log |
