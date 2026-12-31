// Every name that the pinned reconciler reads of its host config is one we give, or is on the
// list below with its reason. A new version of the reconciler is then a diff of this list.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from './kit.mjs';

const FEATURES = {
  'supportsHydration is false: no markup is taken over': `canHydrateActivityInstance canHydrateFormStateMarker canHydrateInstance canHydrateSuspenseInstance
    canHydrateTextInstance clearActivityBoundary clearActivityBoundaryFromContainer clearSuspenseBoundary clearSuspenseBoundaryFromContainer
    commitHydratedActivityInstance commitHydratedContainer commitHydratedInstance commitHydratedSuspenseInstance describeHydratableInstanceForDevWarnings
    diffHydratedPropsForDevWarnings diffHydratedTextForDevWarnings finalizeHydratedChildren flushHydrationEvents getFirstHydratableChild
    getFirstHydratableChildWithinActivityInstance getFirstHydratableChildWithinContainer getFirstHydratableChildWithinSingleton
    getFirstHydratableChildWithinSuspenseInstance getNextHydratableInstanceAfterActivityInstance getNextHydratableInstanceAfterSuspenseInstance
    getNextHydratableSibling getNextHydratableSiblingAfterSingleton getSuspenseInstanceFallbackErrorDetails hideDehydratedBoundary
    hydrateActivityInstance hydrateInstance hydrateSuspenseInstance hydrateTextInstance isFormStateMarkerMatching isSuspenseInstanceFallback
    isSuspenseInstancePending registerSuspenseInstanceRetry shouldDeleteUnhydratedTailInstances unhideDehydratedBoundary validateHydratableInstance
    validateHydratableTextInstance`,
  'supportsPersistence is false: nodes are changed in place': `appendChildToContainerChildSet cloneHiddenInstance cloneHiddenTextInstance cloneInstance
    createContainerChildSet finalizeContainerChildren replaceContainerChildren`,
  'supportsResources is false: no style sheets or scripts': `acquireResource getHoistableRoot getResource createHoistableInstance hydrateHoistable isHostHoistableType
    mayResourceSuspendCommit mountHoistable preloadResource prepareToCommitHoistables releaseResource suspendResource unmountHoistable`,
  'supportsSingletons is false: no <html> or <body>': `acquireSingletonInstance isHostSingletonType isSingletonScope releaseSingletonInstance resolveSingletonInstance`,
  'supportsTestSelectors is false': `findFiberRoot getBoundingRect getTextContent isHiddenSubtree matchAccessibilityRole setFocusIfFocusable setupIntersectionObserver`,
  'only while a <ViewTransition> runs, which startViewTransition says none does': 'addViewTransitionFinishedListener stopViewTransition',
  'gestures: `useSwipeTransition` is not in stable React': `cloneMutableInstance cloneMutableTextInstance cloneRootViewTransitionContainer
    getCurrentGestureOffset measureClonedInstance removeRootViewTransitionClone startGestureTransition`,
  'refs of a <Fragment>: createFragmentInstance refuses them, so there is none': `commitNewChildToFragmentInstance deleteChildFromFragmentInstance
    updateFragmentInstanceFiber`,
  'called only where shouldSetTextContent says so': 'resetTextContent',
};
const left = new Map(Object.entries(FEATURES).flatMap(([why, names]) => names.split(/\s+/).map((name) => [name, why])));

for (const build of ['development', 'production']) {
  test(`host config: every name that the ${build} reconciler reads is given, or left out for a reason`, () => {
    const source = readFileSync(new URL(`../node_modules/react-reconciler/cjs/react-reconciler.${build}.js`, import.meta.url), 'utf8');
    const read = new Set([...source.matchAll(/\$\$\$config\.(\w+)/g)].map(([, name]) => name));
    assert.ok(read.size > 100, 'the way the reconciler reads its config has changed');
    // As source: the renderer itself runs in the app's worker only.
    const renderer = readFileSync(new URL('../renderer.js', import.meta.url), 'utf8');
    const body = renderer.slice(renderer.indexOf('export const hostConfig = {'), renderer.indexOf('const react = Reconciler(hostConfig)'));
    const given = new Set([...body.matchAll(/^  (\w+)\s*[:(,]/gm)].map(([, name]) => name));
    const names = [...read].sort();
    assert.deepEqual(names.filter((n) => !given.has(n) && !left.has(n)), [], 'neither given nor on the list');
    assert.deepEqual([...left.keys()].filter((n) => !read.has(n)), [], 'on the list, and not read any more');
    assert.deepEqual([...left.keys()].filter((n) => given.has(n)), [], 'on the list, and given');
    console.log(`     ${build}: ${read.size} names, ${names.filter((n) => given.has(n)).length} given, ${left.size} left out; given and not read: ${[...given].filter((n) => !read.has(n)).join(', ') || 'none'}`);
  });
}

test('the range for React is the minor version that the reconciler goes with', () => {
  const read = (path) => JSON.parse(readFileSync(new URL(path, import.meta.url), 'utf8'));
  const { peerDependencies: ours } = read('../package.json');
  const { peerDependencies: its } = read('../node_modules/react-reconciler/package.json');
  assert.equal(its.react, `^${ours.react.slice(1)}`);
  assert.equal(ours.react[0], '~');
  assert.equal(ours['@types/react'], ours.react);
});

test('the versions are the pinned ones', () => {
  const pinned = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
  const all = { ...pinned.dependencies, ...pinned.peerDependencies, ...pinned.devDependencies };
  delete all['@able.online/aluminium'];
  for (const [name, version] of Object.entries(all)) {
    assert.match(version, /^\d/, `${name} is pinned exactly`);
    assert.equal(JSON.parse(readFileSync(new URL(`../node_modules/${name}/package.json`, import.meta.url), 'utf8')).version, version);
  }
});
