import type {TurboModule} from 'react-native';
import {TurboModuleRegistry} from 'react-native';

/**
 * orbit on React Native's runtime. `install` puts orbit's native host
 * (`globalThis.__orbitHost`, the methods of `OrbitHost` in src/host.ts) and
 * its module registry (`globalThis.__orbitNative`, see src/modules.ts) on the
 * runtime; orbit's own Hermes host installs the same two without React Native.
 */
export interface Spec extends TurboModule {
  readonly install: () => boolean;
}

export default TurboModuleRegistry.getEnforcing<Spec>('NativeOrbit');
