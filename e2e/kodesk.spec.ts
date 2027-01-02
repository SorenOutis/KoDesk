import { test, expect } from '@playwright/test';

test.describe('Radial Launcher (launcher.html)', () => {
  test('is truly transparent and all 5 buttons + close are visible and clickable', async ({ page }) => {
    await page.setViewportSize({ width: 440, height: 440 });
    await page.goto('/launcher.html');

    // Confirm WebView2 window root is truly transparent (no dark box behind the ring)
    const htmlBg = await page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor);
    const bodyBg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    expect(htmlBg).toBe('rgba(0, 0, 0, 0)');
    expect(bodyBg).toBe('rgba(0, 0, 0, 0)');

    const labels = ['Window PiP', 'Widgets', 'Workspaces', 'Toggle PiP', 'KoDesk'];
    const boxes = [];
    for (const label of labels) {
      const btn = page.getByRole('button', { name: label });
      await expect(btn).toBeVisible();
      await expect(btn).toBeEnabled();
      const box = await btn.boundingBox();
      expect(box).not.toBeNull();
      // Confirm button stays cleanly inside the 440x440 window
      expect(box!.x).toBeGreaterThanOrEqual(0);
      expect(box!.y).toBeGreaterThanOrEqual(0);
      expect(box!.x + box!.width).toBeLessThanOrEqual(440);
      expect(box!.y + box!.height).toBeLessThanOrEqual(440);
      boxes.push({ label, box: box! });
    }

    // Confirm center close button is visible and does not overlap any radial node
    const closeBtn = page.getByRole('button', { name: 'Close launcher' });
    await expect(closeBtn).toBeVisible();
    const closeBox = (await closeBtn.boundingBox())!;

    for (const { label, box } of boxes) {
      const overlapsClose =
        box.x < closeBox.x + closeBox.width &&
        box.x + box.width > closeBox.x &&
        box.y < closeBox.y + closeBox.height &&
        box.y + box.height > closeBox.y;
      expect(overlapsClose, `${label} should not overlap Close button`).toBe(false);
    }

    // Click Window PiP -> sub-panel -> Back
    await page.getByRole('button', { name: 'Window PiP' }).click();
    await expect(page.getByText('No matching windows')).toBeVisible();
    await page.getByRole('button', { name: 'Back to launcher' }).click();
    await expect(page.getByRole('button', { name: 'Widgets' })).toBeVisible();

    // Click Widgets -> shows all 4 MVP widgets -> Back
    await page.getByRole('button', { name: 'Widgets' }).click();
    await expect(page.getByRole('heading', { name: 'Quick Notes' })).toBeVisible();
    await expect(page.getByRole('heading', { name: 'System Monitor' })).toBeVisible();
    await expect(page.getByRole('heading', { name: 'Focus / Pomodoro Timer' })).toBeVisible();
    await expect(page.getByRole('heading', { name: 'AI Agent Activity' })).toBeVisible();
    await page.getByRole('button', { name: 'Back to launcher' }).click();

    // Click Workspaces -> press Escape -> returns to root ring
    await page.getByRole('button', { name: 'Workspaces' }).click();
    await expect(page.getByText('Workspaces')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('button', { name: 'Window PiP' })).toBeVisible();

    // Keyboard shortcut '2' opens Widgets sub-panel and clicking a widget card dismisses/resets cleanly
    await page.keyboard.press('2');
    await expect(page.getByRole('heading', { name: 'Quick Notes' })).toBeVisible();
    await page.getByRole('heading', { name: 'Quick Notes' }).click();
    await expect(page.getByRole('button', { name: 'Window PiP' })).toBeVisible();
  });
});

test.describe('Widget Host (widget-host.html)', () => {
  test('has transparent html/body background', async ({ page }) => {
    await page.setViewportSize({ width: 300, height: 220 });
    await page.goto('/widget-host.html?id=test');
    const htmlBg = await page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor);
    const bodyBg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    expect(htmlBg).toBe('rgba(0, 0, 0, 0)');
    expect(bodyBg).toBe('rgba(0, 0, 0, 0)');
  });
});

test.describe('Main Desktop App (index.html)', () => {
  test('navigates all 6 routes and toggles Apple HIG controls', async ({ page }) => {
    await page.goto('/');

    // Overview
    await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible();

    // Window PiP
    await page.getByRole('link', { name: 'Window PiP' }).click();
    await expect(page.getByRole('heading', { name: 'Window PiP' })).toBeVisible();

    // Widgets
    await page.getByRole('link', { name: 'Widgets' }).click();
    await expect(page.getByRole('heading', { name: 'Widgets' })).toBeVisible();

    // Integrations
    await page.getByRole('link', { name: 'Integrations' }).click();
    await expect(page.getByRole('heading', { name: 'Integrations' })).toBeVisible();

    // Workspaces
    await page.getByRole('link', { name: 'Workspaces' }).click();
    await expect(page.getByRole('heading', { name: 'Workspaces' })).toBeVisible();

    // Settings + Apple HIG segmented Theme control + Reduced Motion pill switch
    await page.getByRole('link', { name: 'Settings' }).click();
    await expect(page.getByRole('heading', { name: 'Settings' })).toBeVisible();

    await page.getByRole('button', { name: 'Light' }).click();
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');

    await page.getByRole('button', { name: 'Dark' }).click();
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');

    // Toggle Reduced Motion switch
    const motionSwitch = page.locator('label.hig-switch').first();
    await motionSwitch.click();
    await expect(page.locator('html')).toHaveClass(/reduced-motion/);
  });
});
