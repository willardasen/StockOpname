import { create } from 'zustand';
import { AuthRepo } from '@/repositories/AuthRepo';
import type { User } from '@/types/database';
import type { LoginCredentials } from '@/types/auth';

interface AuthState {
  user: User | null;
  setup: boolean;
  isAuthenticated: boolean;
  checkAuth: () => Promise<void>;
  login: (credentials: LoginCredentials, replacement?: string) => Promise<boolean>;
  logout: () => Promise<void>;
}
let expiryTimer: ReturnType<typeof setTimeout> | undefined;

export const useAuthStore = create<AuthState>((set, get) => ({
  user: null, setup: false, isAuthenticated: false,
  async checkAuth() {
    localStorage.removeItem('user');
    const { setup, user, expires_at } = await AuthRepo.status();
    clearTimeout(expiryTimer);
    if (user && expires_at) {
      expiryTimer = setTimeout(() => set({ user: null, isAuthenticated: false }), Math.max(0, expires_at * 1000 - Date.now()));
    }
    set({ setup, user, isAuthenticated: Boolean(user) });
  },
  async login(credentials, replacement) {
    if (get().setup) await AuthRepo.createUser(credentials, true);
    else await AuthRepo.login(credentials, replacement);
    await get().checkAuth();
    return true;
  },
  async logout() {
    await AuthRepo.logout();
    clearTimeout(expiryTimer);
    set({ user: null, isAuthenticated: false });
  },
}));
