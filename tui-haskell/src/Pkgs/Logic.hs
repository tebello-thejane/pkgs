-- | Pure helpers: fuzzy ranking, times, paths, sorting (SPEC-tui §5, §7).
module Pkgs.Logic
  ( Rank (..), matchText, matchPackage
  , parseTime, relative, absolute
  , abbrevHome, SortKey (..), sortPackagesOn, compareVersions
  ) where

import Data.Char (isDigit, toLower)
import Data.List (sortBy)
import Data.Maybe (mapMaybe)
import Data.Ord (Down (..), comparing)
import Data.Text (Text)
import Data.Text qualified as T
import Data.Time
import Data.Time.Format.ISO8601 (iso8601ParseM)

import Pkgs.Model

data Rank = Exact | Prefix | Substring | Subsequence deriving (Eq, Ord, Show)

lower :: Text -> Text
lower = T.map toLower  -- one character in, one out, so positions stay valid

-- | Case-insensitive match, with the matched character positions for highlighting.
matchText :: Text -> Text -> Maybe (Rank, [Int])
matchText query candidate
  | T.null q = Nothing
  | not (T.null found) || q == c =
      let at = T.length before
          rank | q == c = Exact
               | at == 0 = Prefix
               | otherwise = Substring
      in Just (rank, [at .. at + T.length q - 1])
  | otherwise = (Subsequence,) <$> go 0 (T.unpack q) (T.unpack c)
  where
    q = lower (T.strip query)
    c = lower candidate
    (before, found) = T.breakOn q c
    go :: Int -> String -> String -> Maybe [Int]
    go _ [] _ = Just []
    go _ _ [] = Nothing
    go i (x : xs) (y : ys)
      | x == y = (i :) <$> go (i + 1) xs ys
      | otherwise = go (i + 1) (x : xs) ys

-- | Best rank over the name and the bins.
matchPackage :: Text -> Package -> Maybe Rank
matchPackage q p = case mapMaybe (fmap fst . matchText q) (pName p : pBins p) of
  [] -> Nothing
  rs -> Just (minimum rs)

parseTime :: Text -> Maybe ZonedTime
parseTime = iso8601ParseM . T.unpack

relative :: UTCTime -> Maybe Text -> Text
relative now stamp = case zonedTimeToUTC <$> (stamp >>= parseTime) of
  Nothing -> "–"
  Just t
    | s < 60 -> "just now"
    | s < 3600 -> n 60 "m"
    | s < 86400 -> n 3600 "h"
    | d < 60 -> n 86400 "d"
    | d < 365 -> n (30 * 86400) "mo"
    | otherwise -> n (365 * 86400) "y"
    where
      s = floor (diffUTCTime now t) :: Int
      d = s `div` 86400
      n k unit = T.pack (show (s `div` k)) <> unit <> " ago"

-- | In the civil time pkgs wrote, so output does not depend on this machine's zone.
absolute :: Text -> Text
absolute t = maybe t (T.pack . formatTime defaultTimeLocale "%-d %b %Y %H:%M") (parseTime t)

abbrevHome :: Text -> Text -> Text
abbrevHome home p
  | T.null home = p
  | p == home = "~"
  | otherwise = maybe p ("~/" <>) (T.stripPrefix (home <> "/") p)

data SortKey = ByName | ByInstalled | BySource | ByVersion deriving (Eq, Show, Enum, Bounded)

-- | Digit runs compare as numbers: 1.9 before 1.10.
compareVersions :: Text -> Text -> Ordering
compareVersions = comparing chunks
  where
    chunks = map piece . T.groupBy (\a b -> isDigit a == isDigit b)
    piece t | T.all isDigit t = Left (read (T.unpack t) :: Integer)
            | otherwise = Right t

-- | Sort by key, ties by name; missing times and versions stay last in both directions.
sortPackagesOn :: SortKey -> Bool -> (a -> Package) -> [a] -> [a]
sortPackagesOn key rev get = sortBy (\a b -> cmp (get a) (get b))
  where
    dir o = if rev then compare EQ o else o
    byName = comparing (lower . pName) <> comparing pKey
    cmp a b = case key of
      ByName -> dir (byName a b)
      BySource -> dir (comparing pSource a b) <> byName a b
      ByInstalled -> nullsLast (comparing Down) (fmap zonedTimeToUTC . (>>= parseTime) . pInstalledAt) a b <> byName a b
      ByVersion -> nullsLast compareVersions pVersion a b <> byName a b
    nullsLast :: (b -> b -> Ordering) -> (Package -> Maybe b) -> Package -> Package -> Ordering
    nullsLast c f a b = case (f a, f b) of
      (Just x, Just y) -> dir (c x y)
      (Nothing, Nothing) -> EQ
      (Nothing, _) -> GT
      (_, Nothing) -> LT
