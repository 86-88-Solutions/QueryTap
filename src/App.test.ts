import { render, screen } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import App from './App.svelte';

test('shows the Listeners screen by default', () => {
  render(App);
  expect(screen.getByRole('button', { name: 'Listeners' })).toHaveProperty('ariaCurrent', 'page');
  expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('Listeners');
});
