-- | Drawing with brick. Colour only reinforces: every state also has its own glyph.
module Pkgs.UI (Name (..), draw, theme) where

import Brick
import Brick.Widgets.Border
import Brick.Widgets.Border.Style (unicodeRounded)
import Brick.Widgets.Border.Style qualified as Border
import Brick.Widgets.Center (centerLayer)
import Data.Aeson (Value (..), encode)
import Data.Aeson.Key qualified as K
import Data.Aeson.KeyMap qualified as KM
import Data.ByteString.Lazy qualified as BL
import Data.Char (isControl)
import Data.List (groupBy)
import Data.Function qualified as F
import Data.Map.Strict qualified as M
import Data.Maybe (fromMaybe)
import Data.Text (Text)
import Data.Text qualified as T
import Data.Text.Encoding (decodeUtf8Lenient)
import Data.Vector qualified as V
import Graphics.Vty qualified as Vty
import Graphics.Vty.Image (safeWcwidth, safeWctwidth)
import Lens.Micro ((^.))

import Pkgs.App
import Pkgs.Logic
import Pkgs.Model
import Pkgs.Process

data Name = TableArea | RowAt !Int | SourceAt !Int | TabAt !View | FilterArea deriving (Eq, Ord, Show)

theme :: Bool -> AttrMap
theme colour = attrMap Vty.defAttr $ if colour then coloured else plain
  where
    coloured =
      [ (a "accent", fg Vty.cyan), (a "bold", s Vty.bold), (a "dim", fg Vty.brightBlack), (a "ok", fg Vty.green)
      , (a "warn", fg Vty.yellow), (a "bad", fg Vty.red), (a "match", fg Vty.yellow `Vty.withStyle` Vty.bold)
      , (a "sel", Vty.white `on'` Vty.blue `Vty.withStyle` Vty.bold), (borderAttr, fg Vty.brightBlack) ]
    plain =
      [ (a "accent", s Vty.bold), (a "bold", s Vty.bold), (a "dim", s Vty.dim), (a "bad", s Vty.bold)
      , (a "match", s Vty.underline), (a "sel", s Vty.reverseVideo) ]
    s = Vty.withStyle Vty.defAttr
    on' = Brick.on
    a = attrName

at :: String -> Widget n -> Widget n
at = withAttr . attrName

-- | Characters that need a plain form under @--ascii@ are swapped here, in one place.
ascii :: St -> Text -> Text
ascii st | oAscii (stOpts st) = T.concatMap swap
         | otherwise = id
  where swap = \case
          '…' -> "~"; '●' -> "+"; '○' -> "."; '✗' -> "x"; '–' -> "-"; '·' -> "|"; '▌' -> ">"
          '◆' -> "*"; '◇' -> "~"; '▲' -> "^"; '▼' -> "v"; '→' -> "->"; '−' -> "-"; '▏' -> "_"
          c -> T.singleton c

-- | A control character from a file name must never reach the terminal.
clean :: Text -> Text
clean = T.map (\c -> if isControl c then '\xFFFD' else c)

label :: St -> Text -> Widget n
label st = txt . ascii st . clean

takeCols, takeColsEnd :: Int -> Text -> Text
takeCols n = go 0
  where go w t = case T.uncons t of
          Just (c, r) | w + safeWcwidth c <= n -> T.cons c (go (w + safeWcwidth c) r)
          _ -> ""
takeColsEnd n = T.reverse . takeCols n . T.reverse

-- | Exactly @n@ columns, cut on the right, or on the left for a path.
cellL, cellR :: St -> Int -> Text -> Text
cellL st n t0 | safeWctwidth t <= n = pad n t
              | otherwise = pad n (takeCols (n - 1) t <> ascii st "…")
  where t = ascii st (clean t0)
cellR st n t0 | safeWctwidth t <= n = pad n t
              | otherwise = pad n (ascii st "…" <> takeColsEnd (n - 1) t)
  where t = ascii st (clean t0)

pad :: Int -> Text -> Text
pad n t = t <> T.replicate (n - safeWctwidth t) " "

dash :: Maybe Text -> Text
dash = fromMaybe "–"

draw :: St -> [Widget Name]
draw st = map (withBorderStyle borders) ([centerLayer (helpBox st) | stHelp st] ++ [whole])
  where
    borders = if oAscii (stOpts st) then Border.ascii else unicodeRounded
    whole = Widget Greedy Greedy $ do
      ctx <- getContext
      let w = ctx ^. availWidthL
          h = ctx ^. availHeightL
          big = w >= 80 && h >= 24
          side = big && stSidebar st
          details = big && stDetails st
          table = tablePane st
          body | details && w >= 150 = table <+> hLimit (w * 2 `div` 5) (detailPane st)
               | details = table <=> vLimit 12 (detailPane st)
               | otherwise = table
      render $ vBox
        [ header st, filterBar st
        , if side then hLimit 24 (sourcePane st) <+> body else body
        , statusBar st ]

line :: [Widget n] -> [Widget n] -> Widget n
line left right = vLimit 1 (hBox (left ++ [fill ' '] ++ right))

header :: St -> Widget Name
header st = line (at "accent" (txt " pkgs  ") : map tab [minBound .. maxBound]) [badge, txt " "]
  where
    tab v = clickable (TabAt v) (at (if v == stView st then "sel" else "dim") (label st (" " <> name v <> " ")))
    name = \case
      All -> "All " <> num (sum (map (length . snd) (M.elems (stRows st))))
      Recent -> "Recent " <> windowText (stWindow st)
      DiffView -> "Diff"
      Dups -> "Dups" <> maybe "" ((" " <>) . num . length . dGroups) (stDups st)
    badge | Just e <- stFailure st = at "bad" (label st ("✗ " <> T.take 70 e))
          | stEnded st = at "ok" (label st "● live")
          | otherwise = at "warn" (label st (progress <> maybe "" (\g -> " · cached " <> relative (stNow st) (Just g)) (stGeneratedAt st)))
    finished = length (filter ((/= Pending) . srProgress) (stSources st))
    progress = "refreshing " <> num finished <> "/" <> num (length (stSources st))

num :: Int -> Text
num = T.pack . show

filterBar :: St -> Widget Name
filterBar st = clickable FilterArea $ line [at "accent" (txt " / "), body] []
  where
    body | stFocus st == OnFilter = at "bold" (label st (stFilter st)) <+> at "accent" (label st "▏")
         | T.null (stFilter st) = at "dim" (txt "filter by name or command")
         | otherwise = at "bold" (label st (stFilter st))

sourcePane :: St -> Widget Name
sourcePane st = borderWithLabel (heading (stFocus st == OnSources) " Sources ") $
  padBottom Max $ vBox (zipWith row [0 ..] (stSources st))
  where
    row i (SrcRow s p) = clickable (SourceAt i) . emphasise i . vLimit 1 $ hBox
      [ txt (" " <> hotkey i <> " "), glyph s p, txt " "
      , (if isChecked st (sId s) then id else at "dim") (txt (cellL st 11 (sId s)))
      , at "dim" (label st (T.justifyRight 5 ' ' (if sAvailable s then num (sourceCount st (sId s)) else "–"))) ]
    emphasise i | stFocus st == OnSources && i == stSrcSel st = forceAttr (attrName "sel")
                | otherwise = id
    hotkey i | i < 9 = num (i + 1)
             | i == 9 = "0"
             | otherwise = " "
    glyph s p | not (isChecked st (sId s)) = at "dim" (label st "○")
              | otherwise = case p of
                  Pending -> at "warn" (label st "…")
                  Done -> at "ok" (label st "●")
                  Failed _ -> at "bad" (label st "✗")

heading :: Bool -> Text -> Widget n
heading focused = at (if focused then "accent" else "bold") . txt

tablePane :: St -> Widget Name
tablePane st = borderWithLabel (heading (stFocus st == OnTable) title) . reportExtent TableArea $
  Widget Greedy Greedy $ do
    ctx <- getContext
    let w = ctx ^. availWidthL
        h = ctx ^. availHeightL - 1
        n = V.length (stItems st)
        -- Only the rows on screen are built, with the selection near the middle.
        top = max 0 (min (n - h) (stSel st - h `div` 2))
        shown = V.toList (V.indexed (V.slice top (max 0 (min h (n - top))) (stItems st)))
    render $ if n == 0
      then at "dim" (label st (" " <> emptyText st)) <=> fill ' '
      else vBox (columns st w (Left ()) : [drawRow w (top + i) x | (i, x) <- shown]) <=> fill ' '
  where
    drawRow w i x = clickable (RowAt i) $
      (if i == stSel st then forceAttr (attrName "sel") else id) (columns st w (Right (i == stSel st, x)))
    title = " " <> ascii st (viewTitle st) <> " "

viewTitle :: St -> Text
viewTitle st = case stView st of
  All -> "Packages"
  Recent -> "Recent · " <> windowText (stWindow st)
  DiffView -> case stDiff st of
    DiffIs (DiffLoaded d) -> "Diff since " <> dBaseline d <> (if needsRecollect st then " · pkgs collected again" else "")
    _ -> "Diff"
  Dups -> "Dups" <> maybe "" (\d -> " · " <> num (length (dGroups d)) <> " commands" <> (if dComplete d then "" else " · incomplete")) (stDups st)

emptyText :: St -> Text
emptyText st = case stView st of
  _ | not (T.null (stFilter st)), stView st /= DiffView || hasDiff -> "Nothing matches the filter."
  All | stEnded st -> "No packages."
      | otherwise -> "Waiting for pkgs…"
  Recent -> "Nothing installed in this window."
  DiffView -> case stDiff st of
    DiffIs NoSnapshot -> "No snapshot yet. Press w to write one."
    DiffIs (DiffFailed e) -> "pkgs diff failed: " <> e
    DiffIs (DiffLoaded _) -> "No changes since the snapshot."
    _ -> "Comparing…"
  Dups -> case stDups st of
    Just _ -> "No command is installed more than once."
    Nothing | stEnded st -> "This pkgs reports no duplicate data."
            | otherwise -> "Duplicate data arrives when the live run finishes."
  where hasDiff = case stDiff st of DiffIs (DiffLoaded _) -> True; _ -> False

-- | The column header, or one row.
columns :: St -> Int -> Either () (Bool, Item) -> Widget Name
columns st w what = vLimit 1 $ case what of
  Left () | stView st == Dups -> at "dim" (txt (dupLine "COMMAND" "STATE" "SOURCE" "VERSION" "PATH"))
          | otherwise -> at "dim" (hBox [txt "  ", txt (cellL st nameW (mark ByName "NAME")), txt " ", mid
              (if isDiff then "CHANGE" else mark ByVersion "VERSION") (mark BySource "SOURCE")
              (mark ByInstalled "INSTALLED") "PATH"])
  Right (sel, CopyItem first cmd c _) ->
    (if sel then label st "▌" else txt " ") <+> txt (T.drop 1 (dupLine (if first then cmd else "")
      ((if cState c == "runs" then "◆ " else "◇ ") <> cState c) (maybe "–" fst (cOwner c)) (dash (cVersion c)) (home (cPath c))))
  Right (sel, PkgItem p ok change) -> (if ok && pRequested p then id else at "dim") $ hBox
    [ if sel then label st "▌ " else txt "  "
    , nameCell p, txt " "
    , mid (maybe (dash (pVersion p)) changeText change) (pSource p) (relative (stNow st) (pInstalledAt p))
          (maybe "–" home (pPath p)) ]
  where
    isDiff = stView st == DiffView
    home = abbrevHome (oHome (stOpts st))
    mark k t | fst (sortOf st) == k = t <> (if snd (sortOf st) then " ▼" else " ▲")
             | otherwise = t
    versionW = if isDiff then 34 else 18
    nameW = max 12 ((w - versionW - 28) * 55 `div` 100)
    pathW = max 4 (w - nameW - versionW - 28)
    mid v s i p = txt (T.intercalate " " [cellL st versionW v, cellL st 9 s, cellL st 11 i, cellR st pathW p])
    dupLine c s src v p = "  " <> T.intercalate " " [cellL st 18 c, cellL st 11 s, cellL st 9 src, cellL st 16 v, cellR st (max 4 (w - 60)) p]
    nameCell p
      | T.length shown /= T.length full = txt shown  -- cut or padded differently: no highlight past the cut
      | otherwise = highlighted
      where
        dup = dupMark st p
        full = clean (pName p) <> dup
        shown = T.stripEnd (cellL st nameW full) `orPad` full
        orPad a b = if a == ascii st (T.stripEnd b) then b else cellL st nameW b
        hits = maybe [] snd (matchText (stFilter st) (pName p))
        highlighted = hBox ([ (if hit then at "match" else id) (label st (T.pack (map snd run')))
                            | run'@((hit, _) : _) <- groupBy ((==) `F.on` fst) [(i `elem` hits, c) | (i, c) <- zip [0 ..] (T.unpack full)] ]
                            ++ [txt (T.replicate (nameW - safeWctwidth (ascii st full)) " ")])

changeText :: Change -> Text
changeText = \case
  Added -> "+ added"
  Removed -> "− removed"
  Changed a b -> "~ " <> dash a <> " → " <> dash b

-- | ◇ if any copy this package owns is hidden, else ◆ if one runs.
dupMark :: St -> Package -> Text
dupMark st p = case [cState c | g <- maybe [] dGroups (stDups st), c <- gCopies g, cOwner c == Just (pKey p)] of
  [] -> ""
  ss | all (== "runs") ss -> " ◆"
     | otherwise -> " ◇"

detailPane :: St -> Widget Name
detailPane st = borderWithLabel (heading False " Details ") (padBottom Max (padRight Max (vBox body)))
  where
    home = abbrevHome (oHome (stOpts st))
    field k v = vLimit 1 (at "dim" (txt (" " <> T.justifyLeft 11 ' ' k <> " ")) <+> label st v)
    body = case (stFocus st, drop (stSrcSel st) (stSources st)) of
      (OnSources, r : _) -> source r
      _ -> case selected st of
        Nothing -> []
        Just (PkgItem p _ c) -> package p c
        Just (CopyItem _ _ _ (Just p)) -> package p Nothing
        Just (CopyItem _ cmd c Nothing) ->
          [ at "bold" (label st (" " <> cmd)), field "path" (home (cPath c)), field "state" (cState c)
          , at "dim" (txt " No source owns this copy.") ]
    source (SrcRow s p) =
      [ at "bold" (label st (" " <> sLabel s)), field "id" (sId s), field "packages" (num (sourceCount st (sId s)))
      , case p of
          Failed e -> at "bad" (label st (" ✗ " <> e))
          _ | not (sEnabled s) -> field "state" "disabled in the config"
            | not (sAvailable s) -> field "state" "not installed here"
            | p == Pending -> field "state" "waiting for pkgs"
            | otherwise -> field "state" "up to date" ]
    package p change =
      [ at "bold" (label st (" " <> pName p <> " " <> dash (pVersion p)))
          <+> at "dim" (label st (" · " <> T.intercalate " · " [pSource p, pScope p, if pRequested p then "requested" else "dependency"])) ]
      ++ [field "change" (changeText c) | Just c <- [change]]
      ++ [ field "installed" (maybe "–" absolute (pInstalledAt p) <> " · " <> relative (stNow st) (pInstalledAt p)
             <> "  (" <> basis (pBasis p) <> ")")
         , field "path" (maybe "–" home (pPath p)) ]
      ++ [field "bins" (T.intercalate ", " (pBins p)) | not (null (pBins p))]
      ++ [field "origin" o | Just o <- [pOrigin p]]
      ++ [ vLimit 1 (at "accent" (txt (" " <> k <> " ")) <+> at "dim" (txt (T.justifyLeft 10 ' ' n)) <+> label st c)
         | (k, n) <- [("x", "remove"), ("u", "upgrade"), ("i", "info")], Just c <- [M.lookup n (pCommands p)] ]
      ++ concat [ duplicate g | g <- maybe [] dGroups (stDups st), any ((== Just (pKey p)) . cOwner) (gCopies g) ]
      ++ [field (K.toText k) (value v) | (k, v) <- KM.toList (pExtra p)]
    duplicate g =
      [ vLimit 1 (label st ((if cState c == "runs" then " ◆ " else " ◇ ") <> gCommand g <> " " <> cState c <> " "
          <> home (cPath c) <> " (" <> T.unwords (maybe "no source" fst (cOwner c) : maybe [] pure (cVersion c)) <> ")"))
      | c <- gCopies g ]
    basis b = maybe b (("mtime:" <>) . home) (T.stripPrefix "mtime:" b)
    value = \case String t -> home t; v -> decodeUtf8Lenient (BL.toStrict (encode v))

statusBar :: St -> Widget Name
statusBar st
  | stPrompt st = line [at "warn" (txt (" Write snapshot? [y/N]" <>
      (if needsRecollect st then "  pkgs will collect again: it cannot save the rows on screen" else "")))] []
  | Just (bad, t) <- stToast st = line [at (if bad then "bad" else "ok") (label st (" " <> t))] []
  | otherwise = line [label st (" " <> place <> " · sort " <> sortName)]
      [at "dim" (label st "? help  / filter  x remove  u upgrade  n recent  d diff  q quit ")]
  where
    n = V.length (stItems st)
    place = num (if n == 0 then 0 else stSel st + 1) <> " of " <> num n
    sortName | stView st == Dups = "command"
             | otherwise = case fst (sortOf st) of
                 ByName -> "name"; ByInstalled -> "installed"; BySource -> "source"; ByVersion -> "version"

helpBox :: St -> Widget Name
helpBox st = hLimit 74 . borderWithLabel (heading True " Keys ") . vBox $
  [ hBox [at "accent" (txt (" " <> T.justifyLeft 22 ' ' k)), padRight Max (label st d)] | (k, d) <- keys ]
  ++ [txt " ", at "dim" (txt (" clipboard: " <> oClipboard (stOpts st) <> ". Nothing is ever run."))]
  where
    keys =
      [ ("j k g G PgDn PgUp", "move; Ctrl-d and Ctrl-u move half a page")
      , ("/", "filter; Enter keeps it, Esc clears it"), ("s  o", "next sort key, reverse")
      , ("n  N", "recent view, next window"), ("d  D", "diff against the newest snapshot, duplicates")
      , ("Esc  [ ]", "back to all, previous and next view"), ("1-9 0", "toggle a source")
      , ("Tab", "sources: Space toggle, Enter only, a all"), ("S  Enter", "hide the sources, the details")
      , ("x  u  i", "copy the remove, upgrade, info command"), ("y  Y", "copy the path, the name")
      , ("w  r", "write a snapshot, refresh"), ("?  q", "help, quit") ]
