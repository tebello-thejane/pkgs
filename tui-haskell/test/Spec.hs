module Main (main) where

import Brick (renderWidget)
import Control.Exception (evaluate)
import Control.Monad (forM_)
import Data.ByteString qualified as B
import Data.IORef
import Data.Map.Strict qualified as M
import Data.Text (Text)
import Data.Text qualified as T
import Data.Text.Lazy qualified as TL
import Data.Time
import Data.Vector qualified as V
import Graphics.Vty qualified as Vty
import Graphics.Vty.Image (safeWctwidth)
import Graphics.Vty.PictureToSpans (displayOpsForPic)
import Graphics.Vty.Span (SpanOp (..))
import System.Environment (setEnv, unsetEnv)
import Test.Hspec

import Pkgs.App
import Pkgs.Logic
import Pkgs.Model
import Pkgs.Process
import Pkgs.UI

shared, spec' :: FilePath
shared = "../tui-fixtures/"
spec' = "../tui-rust/tests/fixtures/"

fake :: FilePath
fake = shared <> "bin/pkgs"

now0 :: UTCTime
now0 = maybe (error "time") zonedTimeToUTC (parseTime "2026-09-23T18:30:00+02:00")

start :: St
start = fst (startUp (initial defaultOpts { oHome = "/home/dev" } now0))

msgs :: [Msg] -> St -> St
msgs ms st = foldl' (\s m -> fst (onMsg m s)) st ms

keys :: String -> St -> St
keys ks st = foldl' (\s k -> fst (press k s)) st ks

press :: Char -> St -> (St, [Effect])
press c = onKey (case c of '\ESC' -> Vty.KEsc; '\n' -> Vty.KEnter; _ -> Vty.KChar c) []

envelope :: FilePath -> IO Envelope
envelope f = B.readFile f >>= either (fail . show) pure . parseEnvelope

-- | The spec's newer shapes: run ids, instance ids and duplicates.
liveSpec :: IO St
liveSpec = do
  env <- envelope (spec' <> "envelope-spec.json")
  let srcs = eSources env
  pure $ msgs ([MLive 1 (EvStart Nothing (eRunId env) srcs)]
    ++ [MLive 1 (EvSource s [p | p <- ePackages env, pSource p == sId s]) | s <- srcs]
    ++ [MLive 1 (EvEnd 0 (eDuplicates env))]) start

stream :: IO [Msg]
stream = do
  ref <- newIORef []
  streamLive fake 1 (\m -> modifyIORef ref (m :))
  reverse <$> readIORef ref

name :: St -> Maybe Text
name st = case selected st of Just (PkgItem p _ _) -> Just (pName p); _ -> Nothing

frame :: (Int, Int) -> St -> [Text]
frame size st = map row (V.toList (displayOpsForPic (renderWidget (Just (theme True)) (draw st) size) size))
  where row = T.concat . map piece . V.toList
        piece = \case
          TextSpan { textSpanText = t } -> TL.toStrict t
          Skip n -> T.replicate n " "
          RowEnd n -> T.replicate n " "

shows' :: [Text] -> Text -> Expectation
shows' f t = T.unpack (T.unlines f) `shouldContain` T.unpack t

main :: IO ()
main = hspec $ do
  describe "contract" $ do
    it "reads the captured envelope" $ do
      env <- envelope (shared <> "envelope-full.json")
      length (ePackages env) `shouldBe` 499
    it "gives every captured row its own identity" $ do
      env <- envelope (shared <> "envelope-full.json")
      M.size (M.fromList [(pKey p, ()) | p <- ePackages env]) `shouldBe` 499
    it "reports a newer schema as such" $ do
      line <- B.takeWhile (/= 10) <$> B.readFile (shared <> "start-schema-2.txt")
      parseEvent line `shouldBe` Left (BadSchema 2)
    it "repairs only unpaired surrogates" $
      forM_ [ ("\"\\ud83d\\ude00\"", "\"\\ud83d\\ude00\""), ("\"\\udce9\"", "\"\\ufffd\""), ("\"\\ud83dx\"", "\"\\ufffdx\"")
            , ("\"\\ud83d\\u0041\"", "\"\\ufffd\\u0041\""), ("\"\\\\udce9\"", "\"\\\\udce9\"") ] $ \(a, b) ->
        repairSurrogates a `shouldBe` b

  describe "logic" $ do
    it "ranks exact, prefix, substring, subsequence" $
      map (fmap fst . matchText "rg") ["rg", "rga", "ergo", "ripgrep", "fd"]
        `shouldBe` [Just Exact, Just Prefix, Just Substring, Just Subsequence, Nothing]
    it "is case-insensitive and reports positions" $
      matchText "EKP" "my-ekphos" `shouldBe` Just (Substring, [3, 4, 5])
    it "compares digit runs as numbers" $ compareVersions "1.9" "1.10" `shouldBe` LT
    it "formats relative times" $
      map (relative now0 . Just) ["2026-09-23T18:29:30+02:00", "2026-09-23T13:00:00+02:00", "2026-09-17T18:00:00+02:00", "junk"]
        `shouldBe` ["just now", "5h ago", "6d ago", "–"]

  describe "process layer, against the fake pkgs" $ do
    it "streams a run to its end" $ do
      ms <- stream
      (length ms, last ms) `shouldBe` (14, MLive 1 (EvEnd 0 Nothing))
    it "stops at a malformed line and names it" $ do
      setEnv "PKGS_FAKE_FIXTURE" "jsonl-malformed.txt"
      ms <- stream
      unsetEnv "PKGS_FAKE_FIXTURE"
      case last ms of
        MLiveFailed 1 why -> T.unpack why `shouldStartWith` "malformed line"
        other -> expectationFailure (take 200 (show other))
    it "tells a missing snapshot from a failed diff" $ do
      setEnv "PKGS_FAKE_NO_SNAPSHOT" "1"
      r <- runDiff fake Fresh
      unsetEnv "PKGS_FAKE_NO_SNAPSHOT"
      r `shouldBe` NoSnapshot
      setEnv "PKGS_FAKE_FAIL" "7"
      r' <- runDiff fake Fresh
      unsetEnv "PKGS_FAKE_FAIL"
      r' `shouldBe` DiffFailed "fake failure"

  describe "app" $ do
    it "shows the cache unconfirmed, then live rows confirmed" $ do
      cache <- readCache fake
      let st = msgs [MCache 1 cache] start
      V.length (stItems st) `shouldBe` 499
      V.any iConfirmed (stItems st) `shouldBe` False
      ms <- stream
      V.all iConfirmed (stItems (msgs ms st)) `shouldBe` True
    it "lets a late cache fill only what the live run has not reported" $ do
      cache <- readCache fake
      ms <- stream
      let st = msgs (take 2 ms ++ [MCache 1 cache]) start  -- start, cargo, then the cache
      V.toList (V.map (pSource . iPkg) (V.filter iConfirmed (stItems st))) `shouldBe` replicate 15 "cargo"
      V.length (stItems st) `shouldBe` 499
    it "keeps a failed source's known rows, unconfirmed" $ do
      st <- liveSpec
      let apt = Source "apt" "APT" True True (Just "boom")
          st' = msgs [MLive 2 (EvSource apt []), MLive 2 (EvEnd 2 Nothing)] (keys "r" st)
      sourceCount st' "apt" `shouldBe` 3
      M.lookup "apt" (stRows st') `shouldSatisfy` maybe False (not . fst)
    it "ignores replies to a superseded run or diff" $ do
      st <- liveSpec
      stEnded (fst (onMsg (MLive 1 (EvEnd 0 Nothing)) (keys "r" st))) `shouldBe` False
      let diffing = keys "d" st
          st' = msgs [MSnapshot (Right "x"), MDiff (stDiffReq diffing) (DiffFailed "old")] diffing
      stDiff st' `shouldNotBe` DiffIs (DiffFailed "old")
    it "holds the selection on its row through sort and refresh" $ do
      st <- keys "jjj" <$> liveSpec
      name (keys "s" st) `shouldBe` name st
      let apt = Source "apt" "APT" True True Nothing
      name (msgs [MLive 2 (EvSource apt [])] (keys "r" st)) `shouldBe` name st
    it "copies commands and never anything else" $ do
      st <- keys "/ekph\n" <$> liveSpec
      map (snd . (`press` st)) "xuiY" `shouldBe`
        [[FxCopy "cargo uninstall ekphos"], [FxCopy "cargo install ekphos"], [FxCopy "cargo info ekphos"], [FxCopy "ekphos"]]
    it "refuses to copy text that lost bytes" $ do
      st <- liveSpec
      let bad = case parseEvent "{\"event\":\"source\",\"source\":{\"id\":\"loose\"},\"packages\":[{\"name\":\"caf\\udce9\",\"source\":\"loose\"}]}" of
            Right ev -> msgs [MLive 1 ev] st
            Left e -> error (show e)
          (st', fx) = press 'Y' (keys "/caf\n" bad)
      fx `shouldBe` [FxExpireToast 1]
      fmap fst (stToast st') `shouldBe` Just True
    it "acts on the selected copy's own package in the duplicates view" $ do
      st <- keys "DG" <$> liveSpec
      snd (press 'x' st) `shouldBe` [FxCopy "cargo uninstall zoxide"]
    it "names the observation on screen for diff and snapshot" $ do
      st <- liveSpec
      snd (press 'd' st) `shouldBe` [FxDiff 2 (Run "20260923T154012-3f9a1c2e")]
      snd (press 'y' (keys "w" st)) `shouldBe` [FxSnapshot (Run "20260923T154012-3f9a1c2e")]
      snd (press 'n' (keys "w" st)) `shouldBe` []
      ms <- stream  -- a pkgs without run ids
      observation (msgs ms start) `shouldBe` Fresh
    it "limits the recent view to its window" $ do
      st <- keys "n" <$> liveSpec
      V.length (stItems st) `shouldBe` 2
      V.length (stItems (keys "NN" st)) `shouldBe` 9 - V.length (V.filter ((== Nothing) . pInstalledAt . iPkg) (stItems (keys "\ESC" st)))
    it "toggles sources and restores them" $ do
      st <- liveSpec
      V.length (stItems (keys "1" st)) `shouldBe` 6
      V.length (stItems (keys "1\ta" st)) `shouldBe` 9

  describe "rendering" $ do
    it "fills the exact width at every size and view" $ do
      st <- liveSpec
      forM_ [(40, 10), (80, 24), (120, 30), (170, 40)] $ \size ->
        forM_ ["", "n", "d", "D", "?", "w", "S", "/zo"] $ \ks -> do
          let f = frame size (keys ks st)
          (size, ks, length f) `shouldBe` (size, ks, snd size)
          filter ((/= fst size) . safeWctwidth) f `shouldBe` []
    it "marks duplicates and shows the matched details" $ do
      f <- frame (120, 30) . keys "/zoxide\n" <$> liveSpec
      f `shows'` "zoxide ◇"
      f `shows'` "cargo uninstall zoxide"
      f `shows'` "● live"
    it "uses only ASCII under --ascii" $ do
      st <- liveSpec
      let plain = st { stOpts = (stOpts st) { oAscii = True } }
      forM_ ["", "D", "n", "?", "/z"] $ \ks ->
        T.filter (> '\x7f') (T.concat (frame (120, 30) (keys ks plain))) `shouldBe` ""
    it "filters and redraws 2 000 rows within 16 ms" $ do
      env <- envelope (shared <> "envelope-full.json")
      let many = take 2000 [ p { pName = pName p <> T.pack (show i), pKey = (pSource p, T.pack (show i) <> snd (pKey p)) }
                           | i <- [0 :: Int ..], p <- ePackages env ]
          st = msgs [MCache 1 (CacheLoaded env { ePackages = many })] start
          paint s = evaluate (T.length (T.concat (frame (120, 30) s)))
      _ <- paint st
      times <- mapM (\ks -> do
        let prior = keys (init ks) st
        _ <- paint prior
        t0 <- getCurrentTime
        _ <- paint (keys [last ks] prior)
        t1 <- getCurrentTime
        pure (realToFrac (diffUTCTime t1 t0) * 1000 :: Double)) ["/a", "/ab", "/li", "/lib", "/e", "/ek"]
      putStrLn ("      keystroke to frame, ms: " <> show (map (\t -> fromIntegral (round (t * 10) :: Int) / 10 :: Double) times))
      maximum times `shouldSatisfy` (< 16)
