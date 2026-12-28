-- | The whole application as pure functions: a key or a message goes in, a new state and a
-- list of effects come out. No terminal and no process, so tests drive it directly.
module Pkgs.App
  ( St (..), Opts (..), defaultOpts, Item (..), Change (..), View (..), Focus (..), Progress (..)
  , SrcRow (..), Window (..), Effect (..), DiffState (..)
  , initial, startUp, onKey, onMsg, selectRow, toggleNth, setView
  , selected, isChecked, windowText, sourceCount, sortOf, observation, duplicateGroups, needsRecollect
  ) where

import Data.List (sortOn)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as M
import Data.Maybe (fromMaybe, isJust, mapMaybe)
import Data.Set (Set)
import Data.Set qualified as S
import Data.Text (Text)
import Data.Text qualified as T
import Data.Time (NominalDiffTime, UTCTime, addUTCTime, zonedTimeToUTC)
import Data.Vector (Vector)
import Data.Vector qualified as V
import Graphics.Vty.Input.Events (Key (..), Modifier (..))

import Pkgs.Logic
import Pkgs.Model
import Pkgs.Process

data View = All | Recent | DiffView | Dups deriving (Eq, Ord, Show, Enum, Bounded)
data Focus = OnTable | OnFilter | OnSources deriving (Eq, Show)
data Progress = Pending | Done | Failed !Text deriving (Eq, Show)
data Window = H1 | H24 | D7 | D30 | Ever deriving (Eq, Show, Enum, Bounded)
data Change = Added | Removed | Changed !(Maybe Text) !(Maybe Text) deriving (Eq, Show)

-- | Which sources are ticked. Two forms, so a source that appears later has a defined state.
data Checked = AllBut !(Set Text) | Only !(Set Text) deriving (Eq, Show)

data SrcRow = SrcRow { srSource :: !Source, srProgress :: !Progress } deriving (Eq, Show)

-- | One line of the table, in any view.
data Item
  = PkgItem { iPkg :: !Package, iConfirmed :: !Bool, iChange :: !(Maybe Change) }
  | CopyItem { iFirst :: !Bool, iCommand :: !Text, iCopy :: !Copy, iOwner :: !(Maybe Package) }
  deriving (Eq, Show)

data DiffState = NotAsked | Loading | DiffIs !DiffResult deriving (Eq, Show)

data Opts = Opts
  { oFilter :: !Text, oView :: !View, oWindow :: !Window, oSources :: !(Maybe [Text]), oUseCache :: !Bool
  , oAscii :: !Bool, oHome :: !Text, oClipboard :: !Text }

defaultOpts :: Opts
defaultOpts = Opts "" All D7 Nothing True False "" ""

data Effect
  = FxCache !Int | FxLive !Int | FxDiff !Int !Observation | FxSnapshot !Observation
  | FxCopy !Text | FxExpireToast !Int | FxQuit
  deriving (Eq, Show)

data St = St
  { stOpts :: !Opts
  , stSources :: ![SrcRow]
  , stRows :: !(Map Text (Bool, [Package]))  -- ^ per source: confirmed by the live run?, rows
  , stDups :: !(Maybe Duplicates)
  , stRun :: !Int                            -- ^ the current live run; replies to others are dropped
  , stRunId :: !(Maybe Text)                 -- ^ from its @start@
  , stEnded :: !Bool
  , stGeneratedAt :: !(Maybe Text)
  , stCacheRunId :: !(Maybe Text)
  , stFailure :: !(Maybe Text)
  , stDiff :: !DiffState
  , stDiffReq :: !Int
  , stView :: !View
  , stWindow :: !Window
  , stSort :: !(Map View (SortKey, Bool))
  , stChecked :: !Checked
  , stFocus :: !Focus
  , stFilter :: !Text
  , stItems :: !(Vector Item)
  , stSel :: !Int
  , stMoved :: !Bool                         -- ^ the selection follows its row once the user has moved it
  , stSrcSel :: !Int
  , stSidebar :: !Bool
  , stDetails :: !Bool
  , stHelp :: !Bool
  , stPrompt :: !Bool
  , stToast :: !(Maybe (Bool, Text))         -- ^ is it an error, text
  , stToastId :: !Int
  , stNow :: !UTCTime
  , stPage :: !Int
  }

initial :: Opts -> UTCTime -> St
initial opts now = refresh Nothing St
  { stOpts = opts, stSources = [], stRows = mempty, stDups = Nothing, stRun = 0, stRunId = Nothing
  , stEnded = False, stGeneratedAt = Nothing, stCacheRunId = Nothing, stFailure = Nothing
  , stDiff = NotAsked, stDiffReq = 0, stView = oView opts, stWindow = oWindow opts
  , stSort = M.fromList [(All, (ByName, False)), (Recent, (ByInstalled, False)), (DiffView, (BySource, False))]
  , stChecked = maybe (AllBut mempty) (Only . S.fromList) (oSources opts)
  , stFocus = OnTable, stFilter = oFilter opts, stItems = mempty, stSel = 0, stMoved = False, stSrcSel = 0
  , stSidebar = True, stDetails = True, stHelp = False, stPrompt = False, stToast = Nothing
  , stToastId = 0, stNow = now, stPage = 10 }

-- | The first effects: the cache read and the live run start together.
startUp :: St -> (St, [Effect])
startUp st = (st' { stDiff = d }, [FxCache 1 | oUseCache (stOpts st)] ++ FxLive 1 : fx)
  where st' = st { stRun = 1 }
        (d, fx) = if stView st == DiffView then (Loading, [FxDiff 0 (observation st')]) else (NotAsked, [])

-- Queries ---------------------------------------------------------------------------------

selected :: St -> Maybe Item
selected st = stItems st V.!? stSel st

isChecked :: St -> Text -> Bool
isChecked st s = case stChecked st of AllBut x -> S.notMember s x; Only x -> S.member s x

windowText :: Window -> Text
windowText = \case H1 -> "1h"; H24 -> "24h"; D7 -> "7d"; D30 -> "30d"; Ever -> "all"

windowLength :: Window -> Maybe NominalDiffTime
windowLength = \case H1 -> Just 3600; H24 -> Just 86400; D7 -> Just 604800; D30 -> Just 2592000; Ever -> Nothing

sourceCount :: St -> Text -> Int
sourceCount st s = maybe 0 (length . snd) (M.lookup s (stRows st))

sortOf :: St -> (SortKey, Bool)
sortOf st = M.findWithDefault (ByName, False) (stView st) (stSort st)

duplicateGroups :: St -> Int
duplicateGroups = maybe 0 (length . dGroups) . stDups

-- | What @d@ and @w@ act on: the data on screen, when this pkgs can name it.
observation :: St -> Observation
observation st
  | stEnded st = maybe Fresh Run (stRunId st)
  | isJust (stCacheRunId st) = Cached
  | otherwise = Fresh

needsRecollect :: St -> Bool
needsRecollect st = observation st == Fresh

-- Building the visible rows ---------------------------------------------------------------

type ItemId = (Text, Text, Text)

itemId :: Item -> ItemId
itemId = \case
  PkgItem p _ c -> (fst (pKey p), snd (pKey p), if c == Just Removed then "removed" else "")
  CopyItem _ cmd c _ -> ("copy", cmd, cPath c)

-- | Change the state, rebuild the rows, and keep the selection on the same row. Rows are
-- looked up by identity taken before the change, never by index.
rebuild :: (St -> St) -> St -> St
rebuild f st = refresh (if stMoved st then itemId <$> selected st else Nothing) (f st)

refresh :: Maybe ItemId -> St -> St
refresh keep st = st { stItems = items, stSel = fromMaybe clamped (keep >>= \k -> V.findIndex ((== k) . itemId) items) }
  where items = V.fromList (buildItems st)
        clamped = if stMoved st then max 0 (min (V.length items - 1) (stSel st)) else 0

buildItems :: St -> [Item]
buildItems st = case stView st of
  Dups -> concatMap group (maybe [] dGroups (stDups st))
  DiffView -> case stDiff st of
    DiffIs (DiffLoaded d) -> ranked $
      [PkgItem p True (Just Added) | p <- dAdded d] ++ [PkgItem p True (Just Removed) | p <- dRemoved d]
        ++ [PkgItem b True (Just (Changed (pVersion a) (pVersion b))) | (a, b) <- dChanged d]
    _ -> []
  Recent -> ranked (filter (inWindow . iPkg) allRows)
  All -> ranked allRows
  where
    q = T.strip (stFilter st)
    allRows = [PkgItem p ok Nothing | (ok, ps) <- M.elems (stRows st), p <- ps]
    (key, rev) = sortOf st
    ranked items
      | T.null q = sorted
      | otherwise = map snd (sortOn fst (mapMaybe (\i -> (, i) <$> matchPackage q (iPkg i)) sorted))
      where sorted = sortPackagesOn key rev iPkg (filter (isChecked st . pSource . iPkg) items)
    inWindow p = case (zonedTimeToUTC <$> (pInstalledAt p >>= parseTime), windowLength (stWindow st)) of
      (Nothing, _) -> False
      (Just _, Nothing) -> True
      (Just t, Just w) -> t >= addUTCTime (negate w) (stNow st)
    byKey = M.fromList [(pKey p, p) | (_, ps) <- M.elems (stRows st), p <- ps]
    -- Filter and ticks select whole groups: a copy makes sense only beside its rivals.
    group (Group cmd copies)
      | (T.null q || isJust (matchText q cmd) || any (isJust . matchPackage q) (mapMaybe snd owned))
          && (null owners || any (isChecked st . fst) owners)
          = [CopyItem (n == 0) cmd c o | (n, (c, o)) <- zip [0 :: Int ..] owned]
      | otherwise = []
      where owned = [(c, cOwner c >>= (`M.lookup` byKey)) | c <- copies]
            owners = mapMaybe cOwner copies

-- Messages --------------------------------------------------------------------------------

onMsg :: Msg -> St -> (St, [Effect])
onMsg msg st = case msg of
  MCache n r | n /= stRun st || stEnded st -> (st, [])
             | otherwise -> onCache r
  MLive n ev | n /= stRun st -> (st, [])
             | otherwise -> onLive ev
  MLiveFailed n why
    | n /= stRun st -> (st, [])
    | otherwise -> (st { stFailure = Just ("pkgs failed: " <> why) }, [])
  MDiff n r | n /= stDiffReq st -> (st, [])
            | otherwise -> (rebuild (\s -> s { stDiff = DiffIs r }) st, [])
  MSnapshot (Left e) -> toast True ("snapshot failed: " <> e) st
  MSnapshot (Right i) -> let (s1, fx) = toast False ("snapshot " <> i) st
                             (s2, fx') = staleDiff s1 in (s2, fx ++ fx')
  MCopied t (Right ()) -> toast False ("copied: " <> t) st
  MCopied _ (Left e) -> toast True ("copy failed: " <> e) st
  MToastExpired n | n == stToastId st -> (st { stToast = Nothing }, [])
                  | otherwise -> (st, [])
  where
    onCache = \case
      CacheLoaded env -> (rebuild (withCache env) st, [])
      NoCache -> (st, [])
      CacheFailed e -> toast True ("cache: " <> e) st
    -- The live run may already have reported: the cache fills only what it has not.
    withCache env s = s
      { stSources = if null (stSources s) then [SrcRow x Pending | x <- eSources env] else stSources s
      , stRows = M.union (stRows s) (M.map (False,) (bySource (ePackages env)))
      , stDups = stDups s `orElse` eDuplicates env
      , stGeneratedAt = eGeneratedAt env, stCacheRunId = eRunId env }
    orElse a b = maybe b Just a
    bySource ps = M.map reverse (M.fromListWith (++) [(pSource p, [p]) | p <- ps])
    onLive = \case
      EvStart _ rid srcs -> (rebuild (\s -> s { stSources = [SrcRow x Pending | x <- srcs], stRunId = rid }) st, [])
      EvSource src ps -> (rebuild (withSource src ps) st, [])
      EvEnd _ dups -> staleDiff (rebuild (ended dups) st)
      EvUnknown -> (st, [])
    -- A failed source was not observed: its known rows stay, unconfirmed.
    withSource src ps s = s
      { stSources = [if sId (srSource r) == sId src then SrcRow src (maybe Done Failed (sError src)) else r | r <- stSources s]
      , stRows = if isJust (sError src) then stRows s else M.insert (sId src) (True, ps) (stRows s) }
    ended dups s = s
      { stEnded = True, stDups = dups, stFailure = Nothing
      , stRows = M.restrictKeys (stRows s) (S.fromList (map (sId . srSource) (stSources s))) }

-- | The diff on hand describes an older observation. Its request number is retired too, so
-- a reply still on its way is dropped.
staleDiff :: St -> (St, [Effect])
staleDiff st
  | stView st == DiffView = (st { stDiffReq = n }, [FxDiff n (observation st)])
  | otherwise = (st { stDiffReq = n, stDiff = NotAsked }, [])
  where n = stDiffReq st + 1

toast :: Bool -> Text -> St -> (St, [Effect])
toast bad t st = (st { stToast = Just (bad, t), stToastId = n }, [FxExpireToast n]) where n = stToastId st + 1

-- Keys ------------------------------------------------------------------------------------

onKey :: Key -> [Modifier] -> St -> (St, [Effect])
onKey key mods st
  | MCtrl `elem` mods = case key of
      KChar 'c' -> (st, [FxQuit])
      KChar 'd' -> move (stPage st `div` 2)
      KChar 'u' | stFocus st == OnFilter -> typed (const "")
                | otherwise -> move (negate (stPage st `div` 2))
      _ -> (st, [])
  | stPrompt st = case key of
      KChar 'y' -> (closed, [FxSnapshot (observation st)])
      _ -> (closed, [])
  | stHelp st = (st { stHelp = False }, [])
  | stFocus st == OnFilter = case key of
      KEsc -> pure' (rebuild (\s -> s { stFilter = "", stFocus = OnTable }) st)
      KEnter -> pure' st { stFocus = OnTable }
      KBS -> typed (T.dropEnd 1)
      KChar '\t' -> pure' st { stFocus = OnTable }
      KChar c -> typed (`T.snoc` c)
      KUp -> move (-1)
      KDown -> move 1
      _ -> (st, [])
  | stFocus st == OnSources, Just r <- onSources = r
  | otherwise = onTable
  where
    pure' s = (s, [])
    closed = st { stPrompt = False }
    move d = pure' (selectRow (stSel st + d) st)
    -- A new filter starts at its best match.
    typed f = pure' (refresh Nothing st { stFilter = f (stFilter st), stMoved = False })
    onSources = case key of
      _ | key `elem` [KChar '\t', KRight, KEsc] -> Just (pure' st { stFocus = OnTable })
      KChar 'j' -> Just (srcMove 1)
      KDown -> Just (srcMove 1)
      KChar 'k' -> Just (srcMove (-1))
      KUp -> Just (srcMove (-1))
      KChar ' ' -> Just (pure' (toggleNth (stSrcSel st) st))
      KEnter | r : _ <- drop (stSrcSel st) (stSources st) ->
        Just (pure' (rebuild (\s -> s { stChecked = Only (S.singleton (sId (srSource r))) }) st))
      KChar 'a' -> Just (pure' (rebuild (\s -> s { stChecked = AllBut mempty }) st))
      _ -> Nothing
    srcMove d = pure' st { stSrcSel = max 0 (min (length (stSources st) - 1) (stSrcSel st + d)) }
    onTable = case key of
      KChar 'q' -> (st, [FxQuit])
      KChar '?' -> pure' st { stHelp = True }
      KChar 'j' -> move 1
      KDown -> move 1
      KChar 'k' -> move (-1)
      KUp -> move (-1)
      KPageDown -> move (stPage st)
      KPageUp -> move (negate (stPage st))
      KChar 'g' -> pure' (selectRow 0 st)
      KHome -> pure' (selectRow 0 st)
      KChar 'G' -> pure' (selectRow maxBound st)
      KEnd -> pure' (selectRow maxBound st)
      KChar '/' -> pure' st { stFocus = OnFilter }
      KChar 's' | stView st /= Dups -> resort (\(k, r) -> (cycled k, r))
      KChar 'o' | stView st /= Dups -> resort (fmap not)
      KChar 'n' -> setView Recent st
      KChar 'N' -> pure' (rebuild (\s -> s { stWindow = cycled (stWindow s) }) st)
      KChar 'd' -> setView DiffView st
      KChar 'D' -> setView Dups st
      KChar ']' -> setView (cycled (stView st)) st
      KChar '[' -> setView (cycled (cycled (cycled (stView st)))) st
      KEsc | stView st /= All -> setView All st
           | otherwise -> pure' (rebuild (\s -> s { stFilter = "" }) st)
      KChar '\t' | stSidebar st -> pure' st { stFocus = OnSources }
      KLeft | stSidebar st -> pure' st { stFocus = OnSources }
      KChar 'S' -> pure' st { stSidebar = not (stSidebar st), stFocus = OnTable }
      KEnter -> pure' st { stDetails = not (stDetails st) }
      KChar 'x' -> copyCommand "remove"
      KChar 'u' -> copyCommand "upgrade"
      KChar 'i' -> copyCommand "info"
      KChar 'y' -> copyPath
      KChar 'Y' -> withPackage (copyText . pName)
      KChar 'w' -> pure' st { stPrompt = True }
      KChar 'r' -> let n = stRun st + 1 in
        ( rebuild (\s -> s { stRun = n, stRunId = Nothing, stEnded = False, stFailure = Nothing
                           , stSources = [r { srProgress = Pending } | r <- stSources s]
                           , stRows = M.map (\(_, ps) -> (False, ps)) (stRows s) }) st
        , [FxLive n] )
      KChar '0' -> pure' (toggleNth 9 st)
      KChar c | c >= '1' && c <= '9' -> pure' (toggleNth (fromEnum c - fromEnum '1') st)
      _ -> (st, [])
    resort f = pure' (rebuild (\s -> s { stSort = M.insert (stView s) (f (sortOf s)) (stSort s) }) st)
    -- U+FFFD stands for bytes that could not be read: such text would be a wrong command.
    copyText t | T.any (== '\xFFFD') t = toast True "not copied: the text holds bytes that are not UTF-8" st
               | otherwise = (st, [FxCopy t])
    withPackage f = case selected st of
      Just (PkgItem p _ _) -> f p
      Just (CopyItem _ _ _ (Just p)) -> f p
      Just (CopyItem _ _ c Nothing) -> toast True ("not in inventory: " <> cPath c) st
      Nothing -> (st, [])
    copyCommand k = withPackage $ \p -> case M.lookup k (pCommands p) of
      Just c -> copyText c
      Nothing -> toast True ("no " <> k <> " command for " <> pName p <> " (" <> pSource p <> ")") st
    copyPath = case selected st of
      Just (CopyItem _ _ c _) -> copyText (cPath c)
      _ -> withPackage $ \p -> maybe (toast True ("no path for " <> pName p) st) copyText (pPath p)

cycled :: (Eq a, Enum a, Bounded a) => a -> a
cycled x = if x == maxBound then minBound else succ x

setView :: View -> St -> (St, [Effect])
setView v st = case (v, stDiff st) of
  (DiffView, d) | d /= Loading, not (loaded d) ->
    let n = stDiffReq st + 1 in (go { stDiffReq = n, stDiff = Loading }, [FxDiff n (observation st)])
  _ -> (go, [])
  where go = rebuild (\s -> s { stView = v, stFocus = OnTable }) st
        loaded = \case DiffIs (DiffLoaded _) -> True; _ -> False

selectRow :: Int -> St -> St
selectRow i st = st { stSel = max 0 (min (V.length (stItems st) - 1) i), stMoved = True }

toggleNth :: Int -> St -> St
toggleNth n st = case drop n (stSources st) of
  r : _ | n >= 0 -> rebuild (\s -> s { stChecked = flipIn (sId (srSource r)) (stChecked s) }) st
  _ -> st
  where flipIn x = \case AllBut s -> AllBut (swap x s); Only s -> Only (swap x s)
        swap x s = if S.member x s then S.delete x s else S.insert x s
