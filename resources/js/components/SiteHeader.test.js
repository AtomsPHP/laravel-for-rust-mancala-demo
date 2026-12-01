import { mount } from '@vue/test-utils';
import { expect, it } from 'vitest';
import SiteHeader from './SiteHeader.vue';

it('opens the Atoms repository in a new tab', () => {
  const header = mount(SiteHeader);
  const link = header.get('a[href="https://github.com/AtomsPHP/atoms"]');
  expect(link.attributes('target')).toBe('_blank');
});
